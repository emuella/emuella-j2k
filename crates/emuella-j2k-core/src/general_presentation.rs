//! Rendered presentation of inputs that only the general Part 1 path decodes.
//!
//! A JP2 or JPH file's palette, component mapping and channel definitions
//! (ISO/IEC 15444-1:2024 I.5.3.4 to I.5.3.6, as ISO/IEC 15444-15:2019 Annex D
//! extends them for JPH) are applied to the image components the general
//! path reconstructs, at any precision the path admits, either sign and any
//! component count. A raw codestream carries no channel metadata, so one
//! component renders as greyscale and three as RGB, as on the
//! profile-scoped routes. Enumerated sYCC is converted to sRGB, and so are
//! channels that a restricted ICC profile describes (I.5.3.3). See
//! docs/jp2-presentation.md for the contract. A caller can opt in to any ICC
//! profile that `emuella-j2k-icc` converts.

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

/// A colour conversion of the leading rendered channels.
enum Conversion<'a> {
    /// Enumerated sYCC: Y, Cb and Cr to R, G and B.
    SYcc,
    /// A restricted ICC profile's channels to sRGB, one for each.
    RestrictedIcc(Box<restricted_icc::Profile>),
    /// Any ICC profile's channels to R, G and B.
    AnyIcc(Box<emuella_j2k_icc::Transform<'a>>),
}

/// A conversion of the first `channels` outputs to `rendered` channels of
/// `format`, which replace them.
struct Converted<'a> {
    conversion: Conversion<'a>,
    channels: usize,
    rendered: usize,
    format: SampleFormat,
}

/// Whether a conversion upsamples subsampled components to the image grid.
fn upsamples(converted: Option<&Converted<'_>>) -> bool {
    matches!(
        converted,
        Some(Converted {
            conversion: Conversion::SYcc,
            ..
        })
    )
}

/// A resolved rendered request over a codestream the general path admits.
pub(crate) struct Plan<'a> {
    codestream: &'a [u8],
    parsed: codestream::Codestream,
    admission: codestream::GeneralPart1Admission,
    /// The channels before any colour conversion.
    outputs: Vec<Output>,
    color_model: ColorModel,
    /// The colour conversion of enumerated sYCC or an ICC profile, if any.
    converted: Option<Converted<'a>>,
}

pub(crate) fn unsupported_presentation(detail: &'static str) -> J2kError {
    unsupported(UnsupportedFeature::ContainerBox, detail)
}

/// Storage format of a rendered channel of `bits` precision: one byte up to
/// eight bits, otherwise little-endian whole bytes, as native output uses.
pub(crate) fn channel_format(bits: u8, signed: bool) -> Result<SampleFormat> {
    if bits > 32 {
        return Err(unsupported_presentation(
            "rendered channels above 32 bits are not implemented",
        ));
    }
    SampleFormat::with_byte_order(bits, signed, (bits > 8).then_some(SampleEndian::Little))
}

/// Resolve a rendered request that the full decode refused as unsupported,
/// both its kept admission predicates and the general Part 1 component path,
/// for a JP2 or JPH file or raw codestream whose codestream the general Part 1
/// admission accepts and whose components hold at most 64 Mi samples. Returns
/// `None` when the general path does not apply, so that refusal stands.
pub(crate) fn for_request<'a>(
    input: &'a [u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: GeneralPart1Inspection,
) -> Result<Option<Plan<'a>>> {
    if options.mode != DecodeMode::Rendered {
        return Ok(None);
    }
    let general = general.for_whole_image(|| primary_codestream_bytes(input, metadata))?;
    match metadata.format {
        InputFormat::J2kCodestream | InputFormat::Htj2kCodestream => {
            let Some((parsed, admission)) = general.into_admitted_whole_image(input)? else {
                return Ok(None);
            };
            let count = parsed.siz.component_count();
            refuse_raw_count(count)?;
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
        InputFormat::Jp2 | InputFormat::Jph => {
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
                // stands, unless the caller asked for any ICC profile, which
                // inspection does not consider.
                GeneralPart1Inspection::Unpresentable(admitted) => {
                    if options.any_icc_profile.is_none()
                        && resolve_jp2(input, &container, &admitted.0, None).is_err()
                    {
                        return Ok(None);
                    }
                    Some(*admitted)
                }
                GeneralPart1Inspection::NotAttempted => {
                    let parsed = codestream::parse(bytes).map_err(map_codestream_error)?;
                    (general_part1_whole_image_is_bounded(Some(bytes), &parsed)
                        && presents(&container, bytes, &parsed))
                    .then(|| admit_general_part1_codestream(bytes, &parsed))
                    .flatten()
                    .map(|admission| (parsed, admission))
                }
            };
            let Some((parsed, admission)) = admitted else {
                return Ok(None);
            };
            let any_icc = options.any_icc_profile.map(|intent| icc::Request {
                intent,
                black_point_compensation: options.icc_black_point_compensation,
            });
            let (outputs, color_model, converted) =
                resolve_jp2(input, &container, &parsed, any_icc)?;
            Plan::new(
                bytes,
                parsed,
                admission,
                outputs,
                color_model,
                converted,
                options,
            )
            .map(Some)
        }
        _ => Ok(None),
    }
}

/// Whether inspection should classify a JP2 or JPH file as supported
/// because the general path renders it, returning the admission it resolved so that a
/// later decode reuses it. A file whose codestream the general path admits
/// but whose channels it does not render, including channels off the image
/// grid, is `Unpresentable`: component requests still decode it.
pub(crate) fn classify_jp2(
    input: &[u8],
    container: &container::Container,
    codestream_bytes: &[u8],
    parsed: &codestream::Codestream,
) -> GeneralPart1Inspection {
    if !presents(container, codestream_bytes, parsed) {
        return GeneralPart1Inspection::NotAttempted;
    }
    let Some(admission) = admit_general_part1_codestream(codestream_bytes, parsed) else {
        return GeneralPart1Inspection::Refused;
    };
    let admitted = Box::new((parsed.clone(), admission));
    match resolve_jp2(input, container, parsed, None).and_then(|(outputs, _, converted)| {
        check_grid(
            codestream_bytes,
            parsed,
            &outputs,
            upsamples(converted.as_ref()),
        )
    }) {
        Ok(()) => GeneralPart1Inspection::Admitted(admitted),
        Err(J2kError::Unsupported { .. }) => GeneralPart1Inspection::Unpresentable(admitted),
        // Classification reports no new errors; a decode resolves the
        // presentation again and fails closed there.
        Err(_) => GeneralPart1Inspection::NotAttempted,
    }
}

/// Resolve a rendered request for a JP2 or JPH file whose boxes are `file` and
/// whose codestream is read from `source`.
pub(crate) fn for_file<'a, S: codestream::source::CodestreamSource>(
    file: &'a [u8],
    container: &container::Container,
    source: &'a codestream::GeneralPart1Source<S>,
    options: &DecodeOptions,
) -> Result<Plan<'a>> {
    let any_icc = options.any_icc_profile.map(|intent| icc::Request {
        intent,
        black_point_compensation: options.icc_black_point_compensation,
    });
    let (outputs, color_model, converted) =
        resolve_jp2(file, container, source.codestream(), any_icc)?;
    Plan::new(
        source.header_bytes(),
        source.codestream().clone(),
        source.admission().clone(),
        outputs,
        color_model,
        converted,
        options,
    )
}

/// Check that a JP2 or JPH file renders with the default options. `file` holds
/// its boxes and `headers` its codestream's marker segments.
pub(crate) fn check_file(
    file: &[u8],
    container: &container::Container,
    headers: &[u8],
    parsed: &codestream::Codestream,
) -> Result<()> {
    let (outputs, _, converted) = resolve_jp2(file, container, parsed, None)?;
    check_grid(headers, parsed, &outputs, upsamples(converted.as_ref()))
}

/// Whether the general presentation applies to a file's codestream: a Part 1
/// codestream in a JP2 file, or an HTJ2K codestream in a JP2 or JPH file
/// (ISO/IEC 15444-15:2019 D.5). Support classification already refuses a
/// JPH file without an HTJ2K codestream as an unsupported input format.
/// A wrapped codestream of the native HTJ2K component-grid profile keeps
/// its existing refusal: that profile's admission serves only a raw
/// codestream.
fn presents(
    container: &container::Container,
    bytes: &[u8],
    parsed: &codestream::Codestream,
) -> bool {
    match parsed.kind {
        codestream::CodestreamKind::J2k => container.kind == container::ContainerKind::Jp2,
        #[cfg(feature = "std")]
        codestream::CodestreamKind::Htj2k => {
            !codestream::is_htj2k_native_component_grid_profile(bytes, parsed)
        }
        // Without `std` the HTJ2K native component-grid admission is not
        // built, so no wrapped codestream has a refusal of that admission to
        // keep and the general presentation presents every one.
        #[cfg(not(feature = "std"))]
        codestream::CodestreamKind::Htj2k => {
            let _ = bytes;
            true
        }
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

/// The enumerated colourspaces of Part 1 (I.5.3.3, Table I.10), and ICC
/// profiles.
enum Colourspace<'a> {
    Greyscale,
    SRgb,
    SYcc,
    RestrictedIcc(Box<restricted_icc::Profile>),
    AnyIcc(Box<emuella_j2k_icc::Transform<'a>>),
}

/// Resolve the rendered outputs, colour model and any colour conversion of
/// a JP2 or JPH file. The container parser has already validated the boxes'
/// structure, their dependencies and the channel rules of I.5.3.6 and, for
/// JPH, of ISO/IEC 15444-15:2019 D.6, so this only selects, except for the
/// colours of an ICC profile, which the container does not count.
///
/// `any_icc` opts in to a profile that Part 1 does not admit in a restricted
/// ICC colour specification, and to an any-ICC one, with that rendering intent.
fn resolve_jp2<'a>(
    input: &'a [u8],
    container: &container::Container,
    parsed: &codestream::Codestream,
    any_icc: Option<icc::Request>,
) -> Result<(Vec<Output>, ColorModel, Option<Converted<'a>>)> {
    if container.codestreams.len() != 1 {
        return Err(unsupported_presentation(
            "general JP2 and JPH presentation requires exactly one codestream",
        ));
    }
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
    // The governing specification is the first colour specification box of
    // the header, whose profile follows its METH, PREC and APPROX fields.
    let profile = || {
        let record =
            child(container::boxes::COLOR_SPECIFICATION).ok_or_else(sample_size_overflow)?;
        let payload = jp2_presentation::payload(input, record)?;
        payload.get(3..).ok_or_else(sample_size_overflow)
    };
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
        None => {
            // A JPH file may omit the colour specification; its colourspace
            // is then unspecified (ISO/IEC 15444-15:2019 D.2).
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "the file specifies no colourspace, so its channels have no rendered colour interpretation; request component mode",
            ));
        }
        Some(container::ColorSpecificationBox {
            method: container::ColorSpecificationMethod::AnyIccProfile,
            ..
        }) => {
            // An input ICC profile of any class (ISO/IEC 15444-15:2019
            // D.4.2).
            let Some(request) = any_icc else {
                return Err(unsupported(
                    UnsupportedFeature::ColorModel,
                    "an any-ICC colour specification is rendered only when the any_icc_profile decode option is set; set it, or request component mode",
                ));
            };
            Colourspace::AnyIcc(Box::new(icc::transform(profile()?, request)?))
        }
        Some(container::ColorSpecificationBox {
            method: container::ColorSpecificationMethod::RestrictedIccProfile,
            ..
        }) => {
            let profile = profile()?;
            match (restricted_icc::parse(profile), any_icc) {
                // A profile that Part 1 admits renders alike with and without
                // the option.
                (Ok(profile), _) => Colourspace::RestrictedIcc(Box::new(profile)),
                (Err(refusal), None) => return Err(refusal),
                (Err(_), Some(request)) => {
                    Colourspace::AnyIcc(Box::new(icc::transform(profile, request)?))
                }
            }
        }
        _ => {
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "general presentation renders enumerated greyscale, sRGB or sYCC; other colour specifications, including a parameterised colourspace, are not implemented; request component mode",
            ));
        }
    };
    let colour_count = match &colourspace {
        Colourspace::Greyscale => 1,
        Colourspace::SRgb | Colourspace::SYcc => 3,
        Colourspace::RestrictedIcc(profile) => profile.colours(),
        Colourspace::AnyIcc(transform) => transform.inputs(),
    };
    let any_icc = matches!(colourspace, Colourspace::AnyIcc(_));
    let icc = any_icc || matches!(colourspace, Colourspace::RestrictedIcc(_));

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
    // Whether a JPH channel has an application-defined colour.
    let mut application_colour = false;
    if let Some(record) = child(container::boxes::CHANNEL_DEFINITION) {
        for entry in jp2_presentation::payload(input, record)?[2..]
            .as_chunks::<6>()
            .0
        {
            let channel = usize::from(u16::from_be_bytes([entry[0], entry[1]]));
            let kind = u16::from_be_bytes([entry[2], entry[3]]);
            let association = usize::from(u16::from_be_bytes([entry[4], entry[5]]));
            // The container bounds the associations of an enumerated
            // colourspace; an ICC profile's colours are counted here.
            if kind <= 2 && (1..0xffff).contains(&association) && association > colour_count {
                return Err(unsupported(
                    UnsupportedFeature::ColorModel,
                    "a channel is associated with a colour that the ICC profile does not describe; request component mode",
                ));
            }
            match (kind, association) {
                // JPH lets several channels share one colour, as for a
                // Bayer pattern placed by component registration
                // (ISO/IEC 15444-15:2019 D.6.2); one rendered sample per
                // colour cannot represent them. A repeated identical entry
                // names no further channel.
                (0, _) if colours[association - 1].is_some_and(|previous| previous != channel) => {
                    return Err(unsupported_presentation(
                        "several channels of one colour are not combined in rendered output; request component mode",
                    ));
                }
                (0, _) => colours[association - 1] = Some(channel),
                (1 | 2, 0) => whole_opacity = Some((channel, kind == 2)),
                (1 | 2, 0xffff) => {
                    return Err(unsupported_presentation(
                        "opacity that is associated with no colour has no rendered meaning",
                    ));
                }
                (1 | 2, _) => colour_opacity[association - 1] = Some((channel, kind == 2)),
                // ISO/IEC 15444-15:2019 D.6.3: the colour is defined by an
                // application, not by the file.
                (3, _) => application_colour = true,
                // A channel of unspecified type is auxiliary data that the
                // rendered image does not include; component mode returns it.
                _ => {}
            }
        }
    } else {
        // Without a definition box every channel is a colour, in order, so an
        // ICC profile must describe each of them. The container counts those
        // of an enumerated colourspace.
        if icc && channels.len() > colour_count {
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "the file has more channels than the ICC profile has colours, and no channel definition box; request component mode",
            ));
        }
        for (index, colour) in colours.iter_mut().enumerate() {
            *colour = Some(index);
        }
    }
    if application_colour {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "a channel's colour is application-defined, so it has no rendered colour interpretation; request component mode",
        ));
    }
    let colours = colours
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| J2kError::InvalidInput {
            offset: None,
            message: "channel definitions do not describe every colour".into(),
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

    if colours.iter().any(|channel| *channel >= channels.len()) {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "the ICC profile describes more colours than the file has channels; request component mode",
        ));
    }
    let mut order = colours;
    let color_model = match opacity {
        None if order.len() == 1 && !any_icc => ColorModel::Grayscale,
        None => ColorModel::Rgb,
        Some((channel, premultiplied)) => {
            // Greyscale with opacity repeats grey into R, G and B, as the
            // retired bounded presentation route did. The conversion of any
            // ICC profile produces R, G and B itself.
            if order.len() == 1 && !any_icc {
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
            if icc {
                // An ICC curve's input is an unsigned value divided by its
                // maximum (ICC.1:2010 10.16); a signed one has no defined
                // input.
                "ICC rendering maps unsigned channel values only; request component mode for signed components"
            } else {
                "enumerated greyscale, sRGB and sYCC render unsigned channel values only; request component mode for signed components"
            },
        ));
    }
    let conversion = match colourspace {
        Colourspace::SYcc => Conversion::SYcc,
        Colourspace::RestrictedIcc(profile) => Conversion::RestrictedIcc(profile),
        Colourspace::AnyIcc(transform) => Conversion::AnyIcc(transform),
        Colourspace::Greyscale | Colourspace::SRgb => {
            return Ok((outputs, color_model, None));
        }
    };
    if color_model == ColorModel::RgbaPremultiplied {
        // Premultiplied colour channels have no defined conversion to
        // premultiplied sRGB.
        return Err(unsupported_presentation(if icc {
            "premultiplied opacity with ICC colour is not implemented"
        } else {
            "premultiplied opacity with sYCC colour is not implemented"
        }));
    }
    // Every channel but a trailing opacity is converted, and the converted
    // channels keep the finest of their precisions. Greyscale with opacity
    // repeats grey into R, G and B, each rendered alike.
    let channels = if matches!(color_model, ColorModel::Grayscale | ColorModel::Rgb) {
        outputs.len()
    } else {
        outputs.len() - 1
    };
    let formats = outputs[..channels].iter().map(|output| output.format);
    let (rendered, format) = if any_icc {
        (3, icc::output_format(formats)?)
    } else {
        let bits = formats
            .map(|format| format.bits_per_sample)
            .max()
            .ok_or_else(sample_size_overflow)?;
        (channels, channel_format(bits, false)?)
    };
    Ok((
        outputs,
        color_model,
        Some(Converted {
            conversion,
            channels,
            rendered,
            format,
        }),
    ))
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

/// One axis of a component's sample grid within the image: the first image
/// coordinate on the reference grid, the component's separation on that
/// axis, and the component's sample count across the image (B.2).
#[derive(Clone, Copy)]
pub(crate) struct Axis {
    origin: u32,
    separation: u32,
    samples: usize,
}

impl Axis {
    pub(crate) fn new(origin: u32, end: u32, separation: u8) -> Result<Self> {
        let separation = u32::from(separation);
        let samples = end.div_ceil(separation) - origin.div_ceil(separation);
        Ok(Self {
            origin,
            separation,
            samples: usize::try_from(samples).map_err(|_| sample_size_overflow())?,
        })
    }

    /// The component's sample count across the image.
    pub(crate) fn samples(self) -> usize {
        self.samples
    }

    /// The component sample that image position `position` (from the image
    /// origin) shows: the sample at or before its reference-grid
    /// coordinate, so that each sample is held over the reference-grid
    /// points up to the next one. Positions before the first sample show
    /// the first sample.
    pub(crate) fn sample(self, position: u32) -> usize {
        let coordinate = u64::from(self.origin) + u64::from(position);
        let separation = u64::from(self.separation);
        let first = u64::from(self.origin).div_ceil(separation);
        let index = (coordinate / separation).saturating_sub(first);
        // Bounded by the sample count, which fits in `usize`.
        (index as usize).min(self.samples - 1)
    }
}

/// The horizontal and vertical sample grids of image component `source`.
fn component_axes(parsed: &codestream::Codestream, source: u16) -> Result<(Axis, Axis)> {
    let component = parsed
        .siz
        .components
        .get(usize::from(source))
        .ok_or_else(sample_size_overflow)?;
    Ok((
        Axis::new(
            parsed.siz.image_origin_x,
            parsed.siz.reference_grid_width,
            component.horizontal_separation,
        )?,
        Axis::new(
            parsed.siz.image_origin_y,
            parsed.siz.reference_grid_height,
            component.vertical_separation,
        )?,
    ))
}

/// Bring a channel plane of a subsampled component to the image grid by
/// sample and hold: each image position takes the component sample at or
/// before it on the reference grid (B.2), and positions before a
/// component's first sample take that sample. ISO/IEC 15444-4:2024 G.3
/// leaves the interpolation method outside the standard's scope; holding
/// each sample is the policy the bounded sYCC rendered partial applies.
fn hold_to_image_grid(
    plane: Vec<u8>,
    bytes: usize,
    (horizontal, vertical): (Axis, Axis),
    width: u32,
    height: u32,
) -> Result<Vec<u8>> {
    let (image_width, image_height) = (
        usize::try_from(width).map_err(|_| sample_size_overflow())?,
        usize::try_from(height).map_err(|_| sample_size_overflow())?,
    );
    if (horizontal.samples, vertical.samples) == (image_width, image_height) {
        return Ok(plane);
    }
    let columns = (0..width).map(|x| horizontal.sample(x)).collect::<Vec<_>>();
    let mut held = Vec::new();
    held.try_reserve_exact(
        image_width
            .checked_mul(image_height)
            .and_then(|pixels| pixels.checked_mul(bytes))
            .ok_or_else(sample_size_overflow)?,
    )
    .map_err(|_| sample_size_overflow())?;
    for y in 0..height {
        let row = vertical.sample(y) * horizontal.samples;
        for &column in &columns {
            let start = (row + column) * bytes;
            held.extend_from_slice(&plane[start..start + bytes]);
        }
    }
    Ok(held)
}

/// The codestream components that rendering `outputs` reconstructs, in
/// ascending order.
fn reconstructed_sources(outputs: &[Output]) -> Vec<u16> {
    let mut sources = outputs
        .iter()
        .map(|output| output.source)
        .collect::<Vec<_>>();
    sources.sort_unstable();
    sources.dedup();
    sources
}

/// The format of each rendered channel: the stored format, except for the
/// channels converted from sYCC or through an ICC profile.
fn rendered_formats(outputs: &[Output], converted: Option<&Converted<'_>>) -> Vec<SampleFormat> {
    let mut formats = Vec::new();
    let mut kept = outputs;
    if let Some(converted) = converted {
        formats.resize(converted.rendered, converted.format);
        kept = &outputs[converted.channels..];
    }
    formats.extend(kept.iter().map(|output| output.format));
    formats
}

/// Refuse rendered channels this presentation does not place on the image
/// grid. Subsampled components are upsampled by sample and hold only in an
/// sYCC rendering, whose conversion needs every component on the grid
/// (ISO/IEC 15444-4 G.3); other renderings keep them unsupported. A
/// component with nonzero registration is refused in every rendering.
fn check_grid(
    codestream: &[u8],
    parsed: &codestream::Codestream,
    outputs: &[Output],
    upsample: bool,
) -> Result<()> {
    for output in outputs {
        let component = parsed
            .siz
            .components
            .get(usize::from(output.source))
            .ok_or_else(sample_size_overflow)?;
        if !upsample {
            refuse_subsampling(
                component.horizontal_separation,
                component.vertical_separation,
            )?;
        }
    }
    refuse_registration(codestream, parsed)
}

/// Refuse a raw codestream that has no rendering as greyscale or RGB.
pub(crate) fn refuse_raw_count(components: u16) -> Result<()> {
    if matches!(components, 1 | 3) {
        return Ok(());
    }
    Err(unsupported(
        UnsupportedFeature::ColorModel,
        "a raw codestream renders as greyscale from one component or RGB from three; request component mode for other counts",
    ))
}

/// Refuse a component off the image grid that no rendering upsamples.
pub(crate) fn refuse_subsampling(horizontal: u8, vertical: u8) -> Result<()> {
    if (horizontal, vertical) == (1, 1) {
        return Ok(());
    }
    Err(unsupported(
        UnsupportedFeature::ComponentLayout,
        "rendered output upsamples subsampled components only for sYCC; request component mode",
    ))
}

/// Refuse nonzero component registration. `codestream` holds the marker
/// segments that the offsets of `parsed` index.
pub(crate) fn refuse_registration(
    codestream: &[u8],
    parsed: &codestream::Codestream,
) -> Result<()> {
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
        converted: Option<Converted<'a>>,
        options: &DecodeOptions,
    ) -> Result<Self> {
        check_grid(codestream, &parsed, &outputs, upsamples(converted.as_ref()))?;
        let formats = rendered_formats(&outputs, converted.as_ref());
        let first = *formats.first().ok_or_else(sample_size_overflow)?;
        if options.target_layout == ComponentLayout::Interleaved
            && formats.iter().any(|format| *format != first)
        {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "interleaved rendered output requires one sample format across its channels; use planar output",
            ));
        }
        // Every rendered channel is a plane on the image grid, and so is every
        // device channel, of which an ICC profile may take more.
        let pixels = u64::from(parsed.image_width()) * u64::from(parsed.image_height());
        let samples = pixels * outputs.len().max(formats.len()) as u64;
        options.limits.lowered_max_output_samples()?;
        check_output_sample_limit(Some(samples), options.limits.max_output_samples)?;
        if let Some(Converted {
            conversion: Conversion::AnyIcc(transform),
            ..
        }) = &converted
        {
            icc::check_work(transform, pixels)?;
        }
        if outputs.len() > formats.len()
            || !codestream::general_part1_components_are_bounded(&parsed.siz)
        {
            // Components that an ICC profile converts to fewer channels may
            // pass the general path's bound on decoded samples, which the
            // caller's limit above does not state.
            //
            // A single tile of the HTJ2K lossless profile with a component
            // above 64 Mi samples has only the general path's bound of
            // 256 Mi decoded samples per request, which a caller's raised
            // `max_output_samples` does not lift: refuse here, as the
            // decode would, so that `decode_shape` describes no rendered
            // request every decode refuses (settled decisions 31 and 32).
            codestream::check_general_part1_request(
                &parsed,
                &admission,
                codestream::GeneralPart1Request {
                    components: Some(&reconstructed_sources(&outputs)),
                    ..codestream::GeneralPart1Request::default()
                },
            )
            .map_err(map_codestream_error)?;
        }
        Ok(Self {
            codestream,
            parsed,
            admission,
            outputs,
            color_model,
            converted,
        })
    }

    /// Whether the rendered channels differ in sample format, which
    /// caller-owned targets cannot describe.
    pub(crate) fn has_mixed_formats(&self) -> bool {
        let formats = rendered_formats(&self.outputs, self.converted.as_ref());
        formats.iter().any(|format| *format != formats[0])
    }

    pub(crate) fn shape(&self, layout: ComponentLayout) -> DecodeShape {
        let formats = rendered_formats(&self.outputs, self.converted.as_ref());
        let count = formats.len() as u16;
        let sample_format = formats[0];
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

    pub(crate) fn decode(
        self,
        options: &DecodeOptions,
        stop: Option<&AtomicBool>,
    ) -> Result<Image> {
        let (codestream, parsed, admission) = (self.codestream, &self.parsed, &self.admission);
        let control = codestream::GeneralPart1Control::default();
        let control = match stop {
            Some(stop) => control.with_stop(stop),
            None => control,
        };
        self.render(options, stop, |request| {
            codestream::decode_general_part1_controlled(
                codestream, parsed, admission, request, control,
            )
        })
    }

    /// The rendered image, whose components `decode` reconstructs.
    pub(crate) fn render(
        &self,
        options: &DecodeOptions,
        stop: Option<&AtomicBool>,
        decode: impl FnOnce(
            codestream::GeneralPart1Request<'_>,
        ) -> codestream::Result<Option<codestream::DecodedImage>>,
    ) -> Result<Image> {
        let sources = reconstructed_sources(&self.outputs);
        let decoded = decode(codestream::GeneralPart1Request {
            components: Some(&sources),
            ..codestream::GeneralPart1Request::default()
        })
        .map_err(map_codestream_error)?
        .ok_or(J2kError::Cancelled)?;
        // The projection and the colour conversion below do not look again.
        if stop.is_some_and(|stop| stop.load(core::sync::atomic::Ordering::Relaxed)) {
            return Err(J2kError::Cancelled);
        }
        let width = self.parsed.image_width();
        let height = self.parsed.image_height();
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
            let axes = component_axes(&self.parsed, output.source)?;
            let pixels = axes
                .0
                .samples
                .checked_mul(axes.1.samples)
                .ok_or_else(sample_size_overflow)?;
            if pixels == 0 || native.len() != pixels * native_bytes {
                return Err(J2kError::InternalInvariant {
                    message: "general rendered reconstruction disagrees with the component grid"
                        .into(),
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
            planes.push(hold_to_image_grid(plane, bytes, axes, width, height)?);
        }
        match &self.converted {
            Some(Converted {
                conversion: Conversion::SYcc,
                format,
                ..
            }) => {
                let [y, cb, cr, ..] = planes.as_mut_slice() else {
                    return Err(sample_size_overflow());
                };
                let stored = [
                    self.outputs[0].format,
                    self.outputs[1].format,
                    self.outputs[2].format,
                ];
                convert_sycc([y, cb, cr], stored, *format)?;
            }
            Some(Converted {
                conversion: Conversion::RestrictedIcc(profile),
                channels,
                format,
                ..
            }) => {
                let stored = self.outputs[..*channels]
                    .iter()
                    .map(|output| output.format)
                    .collect::<Vec<_>>();
                profile.render(&mut planes[..*channels], &stored, *format)?;
            }
            Some(Converted {
                conversion: Conversion::AnyIcc(transform),
                channels,
                format,
                ..
            }) => {
                let inputs = planes
                    .iter()
                    .zip(&self.outputs[..*channels])
                    .map(|(samples, output)| icc::Channel {
                        samples,
                        stride: output.format.bytes_per_sample(),
                        format: output.format,
                    })
                    .collect::<Vec<_>>();
                let pixels = planes[0].len() / self.outputs[0].format.bytes_per_sample();
                let rendered = icc::render(transform, &inputs, pixels, *format)?;
                planes.splice(..*channels, rendered);
            }
            None => {}
        }
        let shape = self.shape(options.target_layout);
        let info = shape.image_info()?;
        let mut component_info = uniform_component_info(&info, false);
        for (descriptor, format) in component_info
            .iter_mut()
            .zip(rendered_formats(&self.outputs, self.converted.as_ref()))
        {
            descriptor.sample_format = format;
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
}

/// The reference-grid span of a window's image positions `start..end` on
/// one axis, widened so that it holds, for every component, the samples
/// that sample and hold shows at those positions: the sample at or before
/// each position's coordinate, or a component's first sample for positions
/// before it (B.2).
fn held_span(start: u32, end: u32, axes: &[Axis]) -> (u32, u32) {
    let (mut low, mut high) = (start, end);
    for axis in axes {
        let first = axis.origin.div_ceil(axis.separation);
        let shown = |coordinate: u32| (coordinate / axis.separation).max(first) * axis.separation;
        low = low.min(shown(start));
        high = high.max(shown(end - 1) + 1);
    }
    (low, high)
}

/// The index, in a window decoded from reference-grid coordinate
/// `window_start`, of the component sample that sample and hold shows at
/// reference-grid coordinate `coordinate`.
fn held_index(axis: Axis, window_start: u32, coordinate: u32) -> usize {
    let first = axis.origin.div_ceil(axis.separation);
    let shown = (coordinate / axis.separation).max(first);
    (shown - window_start.div_ceil(axis.separation)) as usize
}

/// Render `region`, image-relative and at full resolution, of an enumerated
/// sYCC image whose first three components are Y, Cb and Cr, as 8-bit R, G
/// and B planes: the general Part 1 path decodes only the reference-grid
/// area the window's samples come from, and the window is then held to the
/// image grid and converted as the general presentation of the whole image
/// is, so that it equals the same window of that presentation. Returns the
/// planes and the decode's work; `Ok(None)` when `decode`, which decodes the
/// area, was stopped.
pub(crate) fn render_sycc_window(
    parsed: &codestream::Codestream,
    region: Region,
    decode: impl FnOnce(
        codestream::GeneralPart1Request<'_>,
    ) -> codestream::Result<
        Option<(codestream::DecodedImage, codestream::GeneralPart1Work)>,
    >,
) -> Result<Option<([Vec<u8>; 3], codestream::GeneralPart1Work)>> {
    const SOURCES: [u16; 3] = [0, 1, 2];
    let axes = SOURCES
        .iter()
        .map(|&source| component_axes(parsed, source))
        .collect::<Result<Vec<_>>>()?;
    let stored = SOURCES
        .iter()
        .map(|&source| direct_output(parsed, source).map(|output| output.format))
        .collect::<Result<Vec<_>>>()?;
    let (x0, y0) = (
        parsed
            .siz
            .image_origin_x
            .checked_add(region.x)
            .ok_or_else(sample_size_overflow)?,
        parsed
            .siz
            .image_origin_y
            .checked_add(region.y)
            .ok_or_else(sample_size_overflow)?,
    );
    let (x1, y1) = (
        x0.checked_add(region.width)
            .ok_or_else(sample_size_overflow)?,
        y0.checked_add(region.height)
            .ok_or_else(sample_size_overflow)?,
    );
    if region.width == 0
        || region.height == 0
        || x1 > parsed.siz.reference_grid_width
        || y1 > parsed.siz.reference_grid_height
    {
        return Err(J2kError::InternalInvariant {
            message: "rendered sYCC window lies outside the image".into(),
        });
    }
    let horizontal = axes.iter().map(|axes| axes.0).collect::<Vec<_>>();
    let vertical = axes.iter().map(|axes| axes.1).collect::<Vec<_>>();
    let (area_x0, area_x1) = held_span(x0, x1, &horizontal);
    let (area_y0, area_y1) = held_span(y0, y1, &vertical);
    let area = codestream::geometry::ReferenceGridRect::new(area_x0, area_y0, area_x1, area_y1)
        .map_err(map_codestream_error)?;
    let Some((decoded, work)) = decode(codestream::GeneralPart1Request {
        components: Some(&SOURCES),
        region: Some(area),
        ..codestream::GeneralPart1Request::default()
    })
    .map_err(map_codestream_error)?
    else {
        return Ok(None);
    };
    if decoded.components.len() != SOURCES.len() {
        return Err(J2kError::InternalInvariant {
            message: "general rendered reconstruction returned an unexpected component count"
                .into(),
        });
    }
    let (width, height) = (
        usize::try_from(region.width).map_err(|_| sample_size_overflow())?,
        usize::try_from(region.height).map_err(|_| sample_size_overflow())?,
    );
    let pixels = width.checked_mul(height).ok_or_else(sample_size_overflow)?;
    let mut planes: [Vec<u8>; 3] = Default::default();
    for (index, plane) in planes.iter_mut().enumerate() {
        let (horizontal, vertical) = axes[index];
        let bytes = stored[index].bytes_per_sample();
        let window_width = (area_x1.div_ceil(horizontal.separation)
            - area_x0.div_ceil(horizontal.separation)) as usize;
        let window_height = (area_y1.div_ceil(vertical.separation)
            - area_y0.div_ceil(vertical.separation)) as usize;
        let native = &decoded.components[index].samples;
        if native.len() != window_width * window_height * bytes {
            return Err(J2kError::InternalInvariant {
                message: "general rendered reconstruction disagrees with the window grid".into(),
            });
        }
        let columns = (x0..x1)
            .map(|x| held_index(horizontal, area_x0, x))
            .collect::<Vec<_>>();
        plane
            .try_reserve_exact(pixels.checked_mul(bytes).ok_or_else(sample_size_overflow)?)
            .map_err(|_| sample_size_overflow())?;
        for y in y0..y1 {
            let row = held_index(vertical, area_y0, y) * window_width;
            for &column in &columns {
                let start = (row + column) * bytes;
                plane.extend_from_slice(&native[start..start + bytes]);
            }
        }
    }
    let [y, cb, cr] = &mut planes;
    convert_sycc(
        [y, cb, cr],
        [stored[0], stored[1], stored[2]],
        SampleFormat::U8,
    )?;
    Ok(Some((planes, work)))
}

/// Convert unsigned Y, Cb and Cr planes in place to R, G and B planes of
/// `format`.
///
/// Each channel value is first scaled to the 0 to 255 framework of the
/// colourspace (I.5.3.3, with `Lmin` 0 and `Lmax` 255 for sYCC in Table
/// I.10), so that 8-bit channels are used as stored. Chroma is centred on
/// 128 there, and the luma and chroma are combined with the coefficients of
/// the inverse irreversible component transform (G.3, Equations G-12 to
/// G-14), the same projection the bounded sYCC rendered partial applies. Each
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
    // Exactly one for eight-bit output, which then matches the bounded sYCC
    // rendered partial sample for sample.
    let output_scale = maximum(format.bits_per_sample) / 255.0;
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
        let colours = sycc_to_rgb([value(0), value(1), value(2)]);
        for (plane, colour) in rgb.iter_mut().zip(colours) {
            restricted_icc::push_rounded(plane, colour * output_scale, format);
        }
    }
    for (plane, converted) in planes.into_iter().zip(rgb) {
        *plane = converted;
    }
    Ok(())
}

/// R, G and B of Y, Cb and Cr, all in the 0 to 255 framework of sYCC (Equations
/// G-12 to G-14), without rounding or clipping.
pub(crate) fn sycc_to_rgb([y, cb, cr]: [f64; 3]) -> [f64; 3] {
    let (cb, cr) = (cb - 128.0, cr - 128.0);
    [
        y + 1.402 * cr,
        y - 0.344_13 * cb - 0.714_14 * cr,
        y + 1.772 * cb,
    ]
}

/// The largest unsigned value of `bits` precision.
fn maximum(bits: u8) -> f64 {
    ((1_u64 << bits) - 1) as f64
}

/// A native sample stored little-endian and sign-extended to its storage
/// width.
pub(crate) fn native_value(sample: &[u8], signed: bool) -> i64 {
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
    fn eight_bit_sycc_matches_the_bounded_rendered_partial() {
        // Every Y, Cb and Cr on a grid that includes both ends of the range
        // converts as the bounded sYCC rendered partial projects it.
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
