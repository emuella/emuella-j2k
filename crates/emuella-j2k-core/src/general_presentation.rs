//! Rendered presentation on the general Part 1 decoder.
//!
//! A JP2 or JPH file's palette, component mapping and channel definitions
//! (ISO/IEC 15444-1:2024 I.5.3.4 to I.5.3.6, as ISO/IEC 15444-15:2019 Annex D
//! extends them for JPH) are applied to the image components the general
//! path reconstructs, at any precision the path admits, either sign and any
//! component count. A raw codestream carries no channel metadata, so one
//! component renders as greyscale and three as RGB.
//! Enumerated sYCC is converted to sRGB, and so are
//! channels that a restricted ICC profile describes (I.5.3.3) or that a JPH file
//! gives code points of Rec. ITU-T H.273. See
//! docs/jp2-presentation.md for the contract. A caller can opt in to any ICC
//! profile that `emuella-j2k-icc` converts.

use crate::*;
use alloc::vec;

mod partial;

pub(crate) use partial::PartialPlan;

/// One rendered output channel.
struct Output {
    /// Image component that supplies the samples or the palette indices.
    source: u16,
    /// Values of the palette column this channel takes, by palette entry, or
    /// `None` when the component is used directly.
    table: Option<Vec<i64>>,
    format: SampleFormat,
}

/// `METH` of a colour specification by code points (ISO/IEC 15444-15:2019 Table
/// D.2).
pub(crate) const PARAMETERISED: u8 = 5;

/// A colour conversion of the leading rendered channels.
enum Conversion<'a> {
    /// Enumerated sYCC: Y, Cb and Cr to R, G and B.
    SYcc,
    /// A restricted ICC profile's channels to sRGB, one for each.
    RestrictedIcc(Box<restricted_icc::Profile>),
    /// Any ICC profile's channels to R, G and B.
    AnyIcc(Box<emuella_j2k_icc::Transform<'a>>),
    /// Three channels by the code points of Rec. ITU-T H.273 to R, G and B.
    CodePoints(Box<h273::Conversion>),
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
    match converted.map(|converted| &converted.conversion) {
        Some(Conversion::SYcc) => true,
        Some(Conversion::CodePoints(conversion)) => conversion.has_chroma(),
        _ => false,
    }
}

/// A resolved rendered request over a codestream the general path admits.
pub(crate) struct Plan<'a> {
    codestream: &'a [u8],
    parsed: codestream::Codestream,
    admission: codestream::GeneralPart1Admission,
    /// The channels before any colour conversion.
    outputs: Vec<Output>,
    color_model: ColorModel,
    /// The colour conversion of enumerated sYCC, an ICC profile or code points, if any.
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

/// Resolve the whole-image presentation for discovery, owned or caller-owned
/// decoding and diagnostics. Check the codestream admission and output bounds
/// before reconstruction. Return `None` when presentation does not apply,
/// so the caller can preserve its original refusal.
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
    let any_icc = options.any_icc_profile.map(|intent| icc::Request {
        intent,
        black_point_compensation: options.icc_black_point_compensation,
    });
    let Some(plan) = resolve(input, metadata, any_icc, general, |bytes, parsed| {
        general_part1_whole_image_is_bounded(Some(bytes), parsed)
    })?
    else {
        return Ok(None);
    };
    plan.check_whole_image(options)?;
    Ok(Some(plan))
}

/// The channels, colour and codestream of a rendered request for any part of
/// `input`, or `None` when the general path does not render it. `bounded` is
/// whether the request may decode a codestream, given with its parse, that
/// inspection has not admitted; the admission itself sets no bound on it.
fn resolve<'a>(
    input: &'a [u8],
    metadata: &Metadata,
    any_icc: Option<icc::Request>,
    general: GeneralPart1Inspection,
    bounded: impl Fn(&[u8], &codestream::Codestream) -> Result<bool>,
) -> Result<Option<Plan<'a>>> {
    match metadata.format {
        InputFormat::J2kCodestream | InputFormat::Htj2kCodestream => {
            let Some((parsed, admission)) = general.into_admitted(input)? else {
                return Ok(None);
            };
            if !bounded(input, &parsed)? {
                return Ok(None);
            }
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
            Plan::new(input, parsed, admission, outputs, color_model, None).map(Some)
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
                // names that refusal, and so it does for colour code points,
                // which the refusal must name; otherwise the established
                // refusal stands, unless the caller asked for any ICC profile, which
                // inspection does not consider.
                GeneralPart1Inspection::Unpresentable(admitted) => {
                    if any_icc.is_none()
                        && let Err(error) = resolve_jp2(input, &container, &admitted.0, None)
                    {
                        return if has_code_points(&container)
                            || matches!(error, J2kError::AllocationFailed { .. })
                        {
                            Err(error)
                        } else {
                            Ok(None)
                        };
                    }
                    Some(*admitted)
                }
                GeneralPart1Inspection::NotAttempted => {
                    let parsed = codestream::parse(bytes).map_err(map_codestream_error)?;
                    (bounded(bytes, &parsed)? && presents(&container, bytes, &parsed)?)
                        .then(|| admit_general_part1_codestream(bytes, &parsed))
                        .transpose()?
                        .flatten()
                        .map(|admission| (parsed, admission))
                }
            };
            let Some((parsed, admission)) = admitted else {
                return Ok(None);
            };
            let (outputs, color_model, converted) =
                resolve_jp2(input, &container, &parsed, any_icc)?;
            Plan::new(bytes, parsed, admission, outputs, color_model, converted).map(Some)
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
) -> Result<GeneralPart1Inspection> {
    if !presents(container, codestream_bytes, parsed)? {
        return Ok(GeneralPart1Inspection::NotAttempted);
    }
    let Some(admission) = admit_general_part1_codestream(codestream_bytes, parsed)? else {
        return Ok(GeneralPart1Inspection::Refused);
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
        Ok(()) => Ok(GeneralPart1Inspection::Admitted(admitted)),
        Err(J2kError::Unsupported { .. }) => Ok(GeneralPart1Inspection::Unpresentable(admitted)),
        Err(error @ J2kError::AllocationFailed { .. }) => Err(error),
        // Classification reports no new errors; a decode resolves the
        // presentation again and fails closed there.
        Err(_) => Ok(GeneralPart1Inspection::NotAttempted),
    }
}

/// Why inspection finds no rendering for a file whose colour is given by code
/// points, which the refusal names, or `None` for another file.
pub(crate) fn code_point_refusal(
    input: &[u8],
    container: &container::Container,
    parsed: &codestream::Codestream,
) -> Option<(UnsupportedFeature, String)> {
    if !has_code_points(container) {
        return None;
    }
    match resolve_jp2(input, container, parsed, None) {
        Err(J2kError::Unsupported { feature, detail }) => Some((feature, detail)),
        _ => None,
    }
}

/// Whether code points give the colour of a file. A JP2 file has no such
/// method (ISO/IEC 15444-1 I.5.3.3).
fn has_code_points(container: &container::Container) -> bool {
    let method = container.color_specification.map(|color| color.method);
    container.kind == container::ContainerKind::Jph
        && method == Some(container::ColorSpecificationMethod::Vendor(PARAMETERISED))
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
    let plan = resolve_file(file, container, source, any_icc)?;
    plan.check_whole_image(options)?;
    Ok(plan)
}

/// The channels, colour and codestream headers of a rendered request for any
/// part of a file that [`for_file`] describes.
fn resolve_file<'a, S: codestream::source::CodestreamSource>(
    file: &'a [u8],
    container: &container::Container,
    source: &'a codestream::GeneralPart1Source<S>,
    any_icc: Option<icc::Request>,
) -> Result<Plan<'a>> {
    let (outputs, color_model, converted) =
        resolve_jp2(file, container, source.codestream(), any_icc)?;
    Plan::new(
        source.header_bytes(),
        source.codestream().clone(),
        source.admission().clone(),
        outputs,
        color_model,
        converted,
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

/// A plane that the caller keeps, copied when it is borrowed.
fn owned_plane(plane: Cow<'_, [u8]>) -> Result<Vec<u8>> {
    let borrowed = match plane {
        Cow::Owned(plane) => return Ok(plane),
        Cow::Borrowed(plane) => plane,
    };
    let mut owned = Vec::new();
    owned
        .try_reserve_exact(borrowed.len())
        .map_err(|_| allocation_failed())?;
    owned.extend_from_slice(borrowed);
    Ok(owned)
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
) -> Result<bool> {
    Ok(match parsed.kind {
        codestream::CodestreamKind::J2k => container.kind == container::ContainerKind::Jp2,
        #[cfg(feature = "std")]
        codestream::CodestreamKind::Htj2k => {
            !codestream::try_is_htj2k_native_component_grid_profile(bytes, parsed)
                .map_err(map_codestream_error)?
        }
        // Without `std` the HTJ2K native component-grid admission is not
        // built, so no wrapped codestream has a refusal of that admission to
        // keep and the general presentation presents every one.
        #[cfg(not(feature = "std"))]
        codestream::CodestreamKind::Htj2k => {
            let _ = bytes;
            true
        }
    })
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

/// The enumerated colourspaces of Part 1 (I.5.3.3, Table I.10), ICC profiles,
/// and the code points of a JPH file.
enum Colourspace<'a> {
    Greyscale,
    SRgb,
    SYcc,
    RestrictedIcc(Box<restricted_icc::Profile>),
    AnyIcc(Box<emuella_j2k_icc::Transform<'a>>),
    CodePoints(Box<h273::Colour>),
}

/// The box of `box_type` that is first in the JP2 Header box of a file.
fn header_child(
    container: &container::Container,
    box_type: container::FourCc,
) -> Result<Option<&container::BoxRecord>> {
    let header = container
        .boxes
        .iter()
        .find(|record| record.box_type == container::boxes::JP2_HEADER)
        .ok_or_else(sample_size_overflow)?;
    let end = header
        .data_offset
        .checked_add(header.data_len)
        .ok_or_else(sample_size_overflow)?;
    Ok(container.boxes.iter().find(|record| {
        record.box_type == box_type
            && record.header_offset >= header.data_offset
            && record.header_offset < end
    }))
}

/// The profile or code points of the governing specification of a file, which is
/// the first colour specification box of its header: they follow the METH, PREC
/// and APPROX fields.
pub(crate) fn color_contents<'a>(
    input: &'a [u8],
    container: &container::Container,
) -> Result<&'a [u8]> {
    let record = header_child(container, container::boxes::COLOR_SPECIFICATION)?
        .ok_or_else(sample_size_overflow)?;
    let payload = jp2_presentation::payload(input, record)?;
    payload.get(3..).ok_or_else(sample_size_overflow)
}

/// Resolve the rendered outputs, colour model and any colour conversion of
/// a JP2 or JPH file. The container parser has already validated the boxes'
/// structure, their dependencies and the channel rules of I.5.3.6 and, for
/// JPH, of ISO/IEC 15444-15:2019 D.6, so this only selects, except for the
/// colours of an ICC profile or of code points, which the container does not
/// count.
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
    let child = |box_type| header_child(container, box_type);
    let contents = || color_contents(input, container);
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
            Colourspace::AnyIcc(Box::new(icc::transform(contents()?, request)?))
        }
        Some(container::ColorSpecificationBox {
            method: container::ColorSpecificationMethod::RestrictedIccProfile,
            ..
        }) => {
            let profile = contents()?;
            match (restricted_icc::parse(profile), any_icc) {
                // A profile that Part 1 admits renders alike with and without
                // the option.
                (Ok(profile), _) => Colourspace::RestrictedIcc(Box::new(profile)),
                (Err(refusal), None) => return Err(refusal),
                (Err(error @ J2kError::AllocationFailed { .. }), _) => return Err(error),
                (Err(_), Some(request)) => {
                    Colourspace::AnyIcc(Box::new(icc::transform(profile, request)?))
                }
            }
        }
        Some(_) if has_code_points(container) => {
            let points = ColorCodePoints::read(contents()?)?;
            Colourspace::CodePoints(Box::new(h273::Colour::new(points)?))
        }
        _ => {
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "general presentation renders enumerated greyscale, sRGB or sYCC; other colour specifications, including a parameterised colourspace in a JP2 file, are not implemented; request component mode",
            ));
        }
    };
    let colour_count = match &colourspace {
        Colourspace::Greyscale => 1,
        Colourspace::SRgb | Colourspace::SYcc | Colourspace::CodePoints(_) => 3,
        Colourspace::RestrictedIcc(profile) => profile.colours(),
        Colourspace::AnyIcc(transform) => transform.inputs(),
    };
    let any_icc = matches!(colourspace, Colourspace::AnyIcc(_));
    let code_points = matches!(colourspace, Colourspace::CodePoints(_));
    let icc = any_icc || matches!(colourspace, Colourspace::RestrictedIcc(_));

    let palette = child(container::boxes::PALETTE)?
        .map(|record| jp2_presentation::payload(input, record))
        .transpose()?;
    let channels = match child(container::boxes::COMPONENT_MAPPING)? {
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
    if let Some(record) = child(container::boxes::CHANNEL_DEFINITION)? {
        for entry in jp2_presentation::payload(input, record)?[2..]
            .as_chunks::<6>()
            .0
        {
            let channel = usize::from(u16::from_be_bytes([entry[0], entry[1]]));
            let kind = u16::from_be_bytes([entry[2], entry[3]]);
            let association = usize::from(u16::from_be_bytes([entry[4], entry[5]]));
            // The container bounds the associations of an enumerated
            // colourspace; those of an ICC profile or code points are counted
            // here.
            if kind <= 2 && (1..0xffff).contains(&association) && association > colour_count {
                return Err(unsupported(
                    UnsupportedFeature::ColorModel,
                    if code_points {
                        "a channel is associated with a colour that is not one of the three of the file's colour code points; request component mode"
                    } else {
                        "a channel is associated with a colour that the ICC profile does not describe; request component mode"
                    },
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
        // ICC profile or the code points must describe each of them. The
        // container counts those of an enumerated colourspace.
        if (icc || code_points) && channels.len() > colour_count {
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                if code_points {
                    "the file has more channels than the three of its colour code points, and no channel definition box; request component mode"
                } else {
                    "the file has more channels than the ICC profile has colours, and no channel definition box; request component mode"
                },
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
            if code_points {
                "colour code points have three colours, and the file has fewer channels; request component mode"
            } else {
                "the ICC profile describes more colours than the file has channels; request component mode"
            },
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
            } else if code_points {
                "colour code points in a JPH file render unsigned channel values only; request component mode for signed components"
            } else {
                "enumerated greyscale, sRGB and sYCC render unsigned channel values only; request component mode for signed components"
            },
        ));
    }
    let conversion = match colourspace {
        Colourspace::SYcc => Conversion::SYcc,
        Colourspace::RestrictedIcc(profile) => Conversion::RestrictedIcc(profile),
        Colourspace::AnyIcc(transform) => Conversion::AnyIcc(transform),
        Colourspace::CodePoints(colour) => {
            let format = |index: usize| {
                let bits = outputs[index].format.bits_per_sample;
                h273::Channel {
                    bits,
                    signed: false,
                    integer: true,
                    maximum: maximum(bits),
                }
            };
            let conversion = colour.conversion([format(0), format(1), format(2)])?;
            Conversion::CodePoints(Box::new(conversion))
        }
        Colourspace::Greyscale | Colourspace::SRgb => {
            return Ok((outputs, color_model, None));
        }
    };
    if color_model == ColorModel::RgbaPremultiplied {
        // Premultiplied colour channels have no defined conversion to
        // premultiplied sRGB.
        return Err(unsupported_presentation(if icc {
            "premultiplied opacity with ICC colour is not implemented"
        } else if code_points {
            "premultiplied opacity with colour code points is not implemented"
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

    /// The reference-grid coordinate of the component's sample `index`, below
    /// the image's end.
    fn coordinate(self, index: usize) -> u64 {
        let first = u64::from(self.origin.div_ceil(self.separation));
        (first + index as u64) * u64::from(self.separation)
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

/// Which decoded samples of one component a rendered area shows, by its
/// position on each axis: sample and hold gives each position the component
/// sample at or before it on the reference grid (B.2), and a position before
/// the component's first sample takes that sample. ISO/IEC 15444-4:2024 G.3
/// leaves the interpolation method outside the standard's scope; holding
/// each sample is this presentation's policy.
struct Held {
    /// The width and height of the component's decoded samples.
    decoded: (usize, usize),
    columns: Vec<usize>,
    rows: Vec<usize>,
}

impl Held {
    /// The samples that the whole image of `width` by `height` shows.
    fn whole((horizontal, vertical): (Axis, Axis), width: u32, height: u32) -> Self {
        Self {
            decoded: (horizontal.samples, vertical.samples),
            columns: (0..width).map(|x| horizontal.sample(x)).collect(),
            rows: (0..height).map(|y| vertical.sample(y)).collect(),
        }
    }

    /// The shown samples of a decoded plane of `bytes` to a sample. A
    /// component on the image grid shows each of its samples, in place.
    fn show<'a>(&self, plane: &'a [u8], bytes: usize) -> Result<Cow<'a, [u8]>> {
        let (width, height) = self.decoded;
        let expected = width
            .checked_mul(height)
            .and_then(|samples| samples.checked_mul(bytes))
            .ok_or_else(sample_size_overflow)?;
        if expected == 0 || plane.len() != expected {
            return Err(J2kError::InternalInvariant {
                message: "general rendered reconstruction disagrees with the component grid".into(),
            });
        }
        let in_place = |shown: &[usize], decoded: usize| {
            shown.len() == decoded && shown.iter().enumerate().all(|(at, sample)| at == *sample)
        };
        if in_place(&self.columns, width) && in_place(&self.rows, height) {
            return Ok(Cow::Borrowed(plane));
        }
        let mut shown = Vec::new();
        shown
            .try_reserve_exact(
                self.columns
                    .len()
                    .checked_mul(self.rows.len())
                    .and_then(|pixels| pixels.checked_mul(bytes))
                    .ok_or_else(sample_size_overflow)?,
            )
            .map_err(|_| allocation_failed())?;
        for row in &self.rows {
            for column in &self.columns {
                let start = (row * width + column) * bytes;
                shown.extend_from_slice(&plane[start..start + bytes]);
            }
        }
        Ok(Cow::Owned(shown))
    }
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
/// channels converted from sYCC, through an ICC profile or by code points.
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
/// grid. Subsampled components are upsampled by sample and hold only in a
/// rendering of sYCC, whose conversion needs every component on the grid
/// (ISO/IEC 15444-4 G.3), or of code points with chroma; other renderings keep
/// them unsupported. A component with nonzero registration is refused in every rendering.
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
        let axes = component_axes(parsed, output.source)?;
        refuse_empty(axes)?;
    }
    refuse_registration(codestream, parsed)
}

/// Refuse a component without a sample in the rendered image, which leaves
/// nothing to hold.
fn refuse_empty((horizontal, vertical): (Axis, Axis)) -> Result<()> {
    if horizontal.samples != 0 && vertical.samples != 0 {
        return Ok(());
    }
    Err(unsupported(
        UnsupportedFeature::ComponentLayout,
        "a rendered component has no sample in the image at this resolution",
    ))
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
        "rendered output upsamples subsampled components only for sYCC and for colour code points with chroma; request component mode",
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
    ) -> Result<Self> {
        check_grid(codestream, &parsed, &outputs, upsamples(converted.as_ref()))?;
        Ok(Self {
            codestream,
            parsed,
            admission,
            outputs,
            color_model,
            converted,
        })
    }

    /// Refuse an area of `width` by `height` that `layout` cannot hold or
    /// that is above `limits` or the work bound of an ICC conversion.
    fn check_area(
        &self,
        width: u32,
        height: u32,
        layout: ComponentLayout,
        limits: &DecodeLimits,
    ) -> Result<()> {
        let formats = rendered_formats(&self.outputs, self.converted.as_ref());
        let first = *formats.first().ok_or_else(sample_size_overflow)?;
        if layout == ComponentLayout::Interleaved && formats.iter().any(|format| *format != first) {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "interleaved rendered output requires one sample format across its channels; use planar output",
            ));
        }
        // Every rendered channel is a plane on the image grid, and so is every
        // device channel, of which an ICC profile may take more.
        let pixels = u64::from(width) * u64::from(height);
        let samples = pixels * self.outputs.len().max(formats.len()) as u64;
        limits.lowered_max_output_samples()?;
        check_output_sample_limit(Some(samples), limits.max_output_samples)?;
        if let Some(Converted {
            conversion: Conversion::AnyIcc(transform),
            ..
        }) = &self.converted
        {
            icc::check_work(transform, pixels)?;
        }
        Ok(())
    }

    /// Refuse a whole image that the decode would refuse before it reads a
    /// packet.
    fn check_whole_image(&self, options: &DecodeOptions) -> Result<()> {
        self.check_area(
            self.parsed.image_width(),
            self.parsed.image_height(),
            options.target_layout,
            &options.limits,
        )?;
        let rendered = rendered_formats(&self.outputs, self.converted.as_ref()).len();
        if self.outputs.len() > rendered
            || !codestream::general_part1_components_are_bounded(&self.parsed.siz)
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
                &self.parsed,
                &self.admission,
                codestream::GeneralPart1Request {
                    components: Some(&reconstructed_sources(&self.outputs)),
                    ..codestream::GeneralPart1Request::default()
                },
            )
            .map_err(map_codestream_error)?;
        }
        Ok(())
    }

    /// Whether the rendered channels differ in sample format, which
    /// caller-owned targets cannot describe.
    pub(crate) fn has_mixed_formats(&self) -> bool {
        let formats = rendered_formats(&self.outputs, self.converted.as_ref());
        formats.iter().any(|format| *format != formats[0])
    }

    pub(crate) fn shape(&self, layout: ComponentLayout) -> DecodeShape {
        self.area_shape(
            self.parsed.image_width(),
            self.parsed.image_height(),
            layout,
        )
    }

    /// [`Self::shape`] of an area of `width` by `height`.
    fn area_shape(&self, width: u32, height: u32, layout: ComponentLayout) -> DecodeShape {
        let formats = rendered_formats(&self.outputs, self.converted.as_ref());
        let count = formats.len() as u16;
        let sample_format = formats[0];
        DecodeShape {
            width,
            height,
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

    fn whole_area(&self) -> Region {
        Region {
            x: 0,
            y: 0,
            width: self.parsed.image_width(),
            height: self.parsed.image_height(),
        }
    }

    pub(crate) fn description(&self, layout: ComponentLayout) -> Result<RenderedDescription> {
        self.area_description(self.whole_area(), layout)
    }

    /// The same output order, colour conversion and grid for discovery
    /// and for the channels that [`Self::present`] returns.
    fn area_description(
        &self,
        area: Region,
        layout: ComponentLayout,
    ) -> Result<RenderedDescription> {
        let image = self
            .area_shape(area.width, area.height, layout)
            .image_info()?;
        let mut channels = uniform_component_info(&image, false);
        for (descriptor, format) in channels
            .iter_mut()
            .zip(rendered_formats(&self.outputs, self.converted.as_ref()))
        {
            descriptor.sample_format = format;
            descriptor.x_origin = area.x;
            descriptor.y_origin = area.y;
        }
        Ok(RenderedDescription { image, channels })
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
        let area = self.whole_area();
        self.present(
            decoded,
            |source| {
                Ok(Held::whole(
                    component_axes(&self.parsed, source)?,
                    area.width,
                    area.height,
                ))
            },
            area,
            options.target_layout,
            &options.limits,
            stop,
        )
    }

    /// The image of the rendered `area`, from the decoded samples of the
    /// [`reconstructed_sources`] of its channels, of which `held` gives those
    /// that the area shows for a component.
    fn present(
        &self,
        decoded: codestream::DecodedImage,
        held: impl Fn(u16) -> Result<Held>,
        area: Region,
        layout: ComponentLayout,
        limits: &DecodeLimits,
        stop: Option<&AtomicBool>,
    ) -> Result<Image> {
        // The projection and the colour conversion below do not look again.
        if stop.is_some_and(|stop| stop.load(core::sync::atomic::Ordering::Relaxed)) {
            return Err(J2kError::Cancelled);
        }
        let sources = reconstructed_sources(&self.outputs);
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
            let component = &self.parsed.siz.components[usize::from(output.source)];
            let native_bytes = usize::from(component.bits_per_sample).div_ceil(8);
            let native =
                held(output.source)?.show(&decoded.components[position].samples, native_bytes)?;
            let Some(table) = &output.table else {
                planes.push(owned_plane(native)?);
                continue;
            };
            let bytes = output.format.bytes_per_sample();
            let mut plane = Vec::new();
            plane
                .try_reserve_exact(
                    (native.len() / native_bytes)
                        .checked_mul(bytes)
                        .ok_or_else(sample_size_overflow)?,
                )
                .map_err(|_| allocation_failed())?;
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
            planes.push(plane);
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
                conversion: Conversion::CodePoints(conversion),
                channels,
                format,
                ..
            }) => {
                let stored = &self.outputs[..*channels];
                convert_code_points(conversion, &mut planes[..*channels], stored, *format)?;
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
        let RenderedDescription {
            image: info,
            channels: component_info,
        } = self.area_description(area, layout)?;
        let data = match layout {
            ComponentLayout::Planar => ImageData::Planes(planes),
            ComponentLayout::Interleaved => ImageData::Interleaved(interleave_planes_on_threads(
                &planes,
                area.width,
                area.height,
                info.sample_format,
                limits.decode_threads(),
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
/// G-14). Each
/// result is scaled to the output precision, rounded to the nearest
/// integer, halves upwards, and clipped to its range.
fn convert_sycc(
    planes: [&mut Vec<u8>; 3],
    stored: [SampleFormat; 3],
    format: SampleFormat,
) -> Result<()> {
    let scale = stored.map(|format| 255.0 / maximum(format.bits_per_sample));
    // Exactly one for eight-bit output.
    let output_scale = maximum(format.bits_per_sample) / 255.0;
    convert_three(planes, stored, format, |samples| {
        sycc_to_rgb(core::array::from_fn(|index| samples[index] * scale[index]))
            .map(|colour| colour * output_scale)
    })
}

/// Convert the unsigned planes of three `channels` in place to R, G and B planes
/// of `format`, by the code points of Rec. ITU-T H.273.
fn convert_code_points(
    conversion: &h273::Conversion,
    planes: &mut [Vec<u8>],
    channels: &[Output],
    format: SampleFormat,
) -> Result<()> {
    let ([first, second, third], [a, b, c]) = (planes, channels) else {
        return Err(sample_size_overflow());
    };
    let stored = [a.format, b.format, c.format];
    let steps = maximum(format.bits_per_sample);
    convert_three([first, second, third], stored, format, |samples| {
        conversion.convert(samples).map(|colour| colour * steps)
    })
}

/// Replace three planes of unsigned samples of the `stored` formats by those
/// that `convert` gives, in steps of `format`, for the samples of each pixel.
fn convert_three(
    planes: [&mut Vec<u8>; 3],
    stored: [SampleFormat; 3],
    format: SampleFormat,
    convert: impl Fn([f64; 3]) -> [f64; 3],
) -> Result<()> {
    let bytes = stored.map(|format| format.bytes_per_sample());
    let pixels = planes[0].len() / bytes[0];
    if (0..3).any(|index| planes[index].len() != pixels * bytes[index]) {
        return Err(J2kError::InternalInvariant {
            message: "converted channel planes disagree in length".into(),
        });
    }
    let output_bytes = format.bytes_per_sample();
    let mut rgb: [Vec<u8>; 3] = Default::default();
    for plane in &mut rgb {
        plane
            .try_reserve_exact(
                pixels
                    .checked_mul(output_bytes)
                    .ok_or_else(sample_size_overflow)?,
            )
            .map_err(|_| allocation_failed())?;
    }
    for pixel in 0..pixels {
        let value = |index: usize| {
            let sample = &planes[index][pixel * bytes[index]..(pixel + 1) * bytes[index]];
            native_value(sample, false) as f64
        };
        let colours = convert([value(0), value(1), value(2)]);
        for (plane, colour) in rgb.iter_mut().zip(colours) {
            restricted_icc::push_rounded(plane, colour, format);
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
    fn eight_bit_sycc_rounds_the_decimal_equation() {
        // Every Y, Cb and Cr on a grid that includes both ends of the range.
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
