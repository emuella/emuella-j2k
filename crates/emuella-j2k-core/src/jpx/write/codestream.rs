//! What codestreams are, and the headers that describe them.

use super::{broken, refuse};
use crate::*;
use alloc::format;
use container::jpx::write::{CodestreamHeaders, codestream_rights};

/// What the headers and the requirements of a file say of a codestream.
pub(super) struct Coded {
    width: u32,
    height: u32,
    /// The number of components.
    components: u16,
    /// Their formats when they are decoded, or `None` when a transformation of
    /// ISO/IEC 15444-2 makes components whose formats only the caller states.
    formats: Option<Vec<JpxSampleFormat>>,
    /// The features that it needs (Table M.14, pages 183 to 185).
    pub(super) features: Vec<u16>,
    /// Whether ISO/IEC 15444-2 is needed to decode it.
    pub(super) part2: bool,
    /// Whether all code-blocks, or only some, are of ISO/IEC 15444-15.
    pub(super) high_throughput: Option<codestream::Part15CodeBlockMode>,
}

impl Coded {
    /// Describe the one codestream that `bytes` are.
    pub(super) fn new(bytes: &[u8]) -> Result<Self> {
        if !bytes.starts_with(&[0xff, 0x4f, 0xff, 0x51]) {
            return refuse(
                "codestreams",
                "a codestream begins with its SOC and SIZ markers, and is in no file",
            );
        }
        let metadata = inspect(bytes, &InspectOptions::default())?;
        let part2 = metadata.codestream.and_then(|info| info.part2);
        let mut high_throughput = None;
        match codestream::parse(bytes) {
            Ok(parsed) => {
                if codestream_end(&parsed) != Some(bytes.len()) {
                    return refuse(
                        "codestreams",
                        "a codestream ends with its EOC marker, and nothing follows",
                    );
                }
                high_throughput = parsed
                    .capability
                    .and_then(|capability| capability.part15)
                    .map(|part15| part15.code_block_mode);
            }
            // Of a use of ISO/IEC 15444-2 only the markers are read.
            Err(error) if part2.is_some() && !error.is_allocation_failure() => {
                if !bytes.ends_with(&[0xff, 0xd9]) {
                    return refuse("codestreams", "a codestream ends with its EOC marker");
                }
            }
            Err(error) => return Err(map_codestream_error(error)),
        }

        // SIZ, which follows SOC (Part 1, A.5.1).
        let truncated = || broken("a codestream has no whole SIZ marker segment".into());
        let size = bytes.first_chunk::<42>().ok_or_else(truncated)?;
        let field =
            |at: usize| u32::from_be_bytes([size[at], size[at + 1], size[at + 2], size[at + 3]]);
        let capabilities = u16::from_be_bytes([size[6], size[7]]);
        let mut components = u16::from_be_bytes([size[40], size[41]]);
        let coded = bytes
            .get(42..42 + 3 * usize::from(components))
            .ok_or_else(truncated)?;
        let mut formats = Some(
            coded
                .as_chunks::<3>()
                .0
                .iter()
                .map(|component| {
                    JpxSampleFormat::new((component[0] & 0x7f) + 1, component[0] & 0x80 != 0)
                })
                .collect::<Vec<_>>(),
        );
        if let Some(reconstructed) = part2
            .as_ref()
            .and_then(|part2| part2.reconstructed_components)
        {
            components = reconstructed;
            formats = None;
        } else if part2.as_ref().is_some_and(|part2| {
            part2
                .used
                .contains(&Part2Extension::NonLinearPointTransform)
        }) {
            // A file has the depths after the transformation (M.11.5.1, page
            // 190), which SIZ does not have.
            let options = DecodeOptions::default()
                .with_mode(DecodeMode::Components)
                .with_target_layout(ComponentLayout::Planar);
            formats = match decode_component_info(bytes, &options) {
                Ok(own) => {
                    let own = own.iter().map(|one| &one.sample_format);
                    let own = own.map(|one| JpxSampleFormat::new(one.bits_per_sample, one.signed));
                    Some(own.collect())
                }
                Err(error @ J2kError::AllocationFailed { .. }) => return Err(error),
                Err(_) => None,
            };
        }
        let area = |end: usize, start: usize| field(end).checked_sub(field(start));
        let (Some(width @ 1..), Some(height @ 1..)) = (area(8, 16), area(12, 20)) else {
            return Err(broken("a codestream has no image area".into()));
        };
        if !(1..=16_384).contains(&components)
            || formats
                .iter()
                .flatten()
                .any(|format| format.bits_per_sample > 38)
        {
            return Err(broken(
                "a codestream has more than 16384 components or 38 bits".into(),
            ));
        }
        let mut features = Vec::new();
        match (&part2, high_throughput) {
            (Some(part2), high_throughput) => {
                // Those that Rsiz declares, and those that the headers use:
                // Rsiz has no bit for some, such as a start of the bypass.
                let mut extensions = part2.declared.iter().chain(&part2.used);
                // The baseline has a nonlinear transformation, and what a
                // reader need not know of to decode (M.9.2.3, page 176), as
                // the lengths of precincts are (A.3.14, page 51). Nothing
                // else is told apart here.
                let baseline = extensions.clone().all(|one| {
                    matches!(
                        one,
                        Part2Extension::NonLinearPointTransform | Part2Extension::PrecinctLengths
                    )
                });
                features.push(if baseline { 72 } else { 6 });
                if extensions.any(|one| *one == Part2Extension::BlockCoderExtensions) {
                    features.push(84);
                }
                if high_throughput.is_some() {
                    features.push(86);
                }
            }
            (None, Some(_)) => features.push(86),
            // Rsiz (Part 1, Table A.10): Profile 0, which every JP2 reader
            // decodes, Profile 1, and all else.
            (None, None) => match capabilities {
                1 => {}
                2 => features.push(4),
                _ => features.push(5),
            },
        }
        Ok(Self {
            width,
            height,
            components,
            formats,
            features,
            part2: part2.is_some(),
            high_throughput,
        })
    }

    /// The Image Header box, and the formats of components that differ.
    fn image(
        &self,
        rights: bool,
        unknown_color: bool,
    ) -> Result<(JpxImageHeader, Option<Vec<JpxSampleFormat>>)> {
        let Some(formats) = &self.formats else {
            return refuse(
                "codestream_headers",
                "a codestream whose components a transformation of ISO/IEC 15444-2 makes needs \
                 an image header that states what they are",
            );
        };
        let uniform = formats.iter().all(|format| *format == formats[0]);
        let header = JpxImageHeader::new(
            self.width,
            self.height,
            self.components,
            uniform.then(|| formats[0]),
        )
        .with_unknown_color_space(unknown_color)
        .with_intellectual_property(rights);
        Ok((header, (!uniform).then(|| formats.clone())))
    }

    /// Whether `header` states what this is.
    fn is(&self, header: &JpxCodestreamHeader<'_>) -> bool {
        let Some(image) = &header.image else {
            return false;
        };
        let formats = match (image.sample_format, &header.component_formats) {
            (Some(format), None) => alloc::vec![format; usize::from(image.components)],
            // One format is stated in the Image Header box alone.
            (None, Some(formats)) if formats.iter().any(|one| *one != formats[0]) => {
                formats.clone()
            }
            _ => return false,
        };
        (image.width, image.height, image.components) == (self.width, self.height, self.components)
            && formats.len() == usize::from(self.components)
            && self.formats.as_ref().is_none_or(|own| *own == formats)
            && image.compression_type == 7
    }
}

/// Complete the headers of `contents` for the codestreams `coded`: each says
/// what its codestream is, unless the JP2 Header box does.
pub(super) fn headers<'a>(
    contents: &JpxContents<'a>,
    coded: &[Coded],
) -> Result<CodestreamHeaders<'a>> {
    let Some(first) = coded.first() else {
        return refuse("codestreams", "a file has a codestream at least");
    };
    let mut extended_count = 0_u64;
    for one in &contents.extensions {
        let count = u64::from(one.repetitions).saturating_mul(one.codestream_headers.len() as u64);
        extended_count = extended_count.saturating_add(count);
    }
    // M.11.6 (page 190) and M.11.21 (page 223).
    let count = "a file has no codestream header, or one for each codestream, with those that its \
                 extensions repeat";
    let Some(top) = usize::try_from(extended_count)
        .ok()
        .and_then(|extended| coded.len().checked_sub(extended))
        .filter(|top| *top != 0)
    else {
        return refuse("codestream_headers", count);
    };
    if !contents.codestream_headers.is_empty() && contents.codestream_headers.len() != top {
        return refuse("codestream_headers", count);
    }

    let mut default = contents.default_codestream_header.clone();
    let unknown_color = default
        .image
        .as_ref()
        .is_some_and(|image| image.unknown_color_space);
    let everywhere = codestream_rights(contents, JpxMetadataPlace::Jp2Header);
    match &default.image {
        Some(image) => {
            check_image(image, everywhere, "default_codestream_header")?;
            let formats = first.formats.as_ref();
            if image.sample_format.is_none() && default.component_formats.is_none() {
                default.component_formats = formats.cloned();
            }
        }
        None if default.component_formats.is_some() => {
            return refuse("default_codestream_header", WITHOUT_IMAGE);
        }
        None => {
            // Without one, each codestream has its own.
            if first.formats.is_some() {
                let (image, formats) = first.image(everywhere, unknown_color)?;
                default.image = Some(image);
                default.component_formats = formats;
            }
        }
    }

    // The header of the codestreams `numbers`, whose own box is at `place`.
    let complete = |header: &mut JpxCodestreamHeader<'a>,
                    place: JpxMetadataPlace,
                    parameter: &'static str,
                    numbers: &mut dyn Iterator<Item = usize>|
     -> Result<bool> {
        let rights = codestream_rights(contents, place);
        let mut numbers = numbers.map(|number| &coded[number]).peekable();
        let Some(first) = numbers.peek() else {
            return Ok(false);
        };
        let mut added = false;
        match &header.image {
            Some(image) => {
                check_image(image, rights, parameter)?;
                if image.sample_format.is_none() && header.component_formats.is_none() {
                    header.component_formats = first.formats.clone();
                }
            }
            None if header.component_formats.is_some() => {
                return refuse(parameter, WITHOUT_IMAGE);
            }
            None => {
                let default_applies = first.is(&default)
                    && default
                        .image
                        .as_ref()
                        .is_some_and(|image| image.intellectual_property == rights);
                if !default_applies {
                    let (image, formats) = first.image(rights, unknown_color)?;
                    header.image = Some(image);
                    header.component_formats = formats;
                    added = true;
                }
            }
        }
        let applies = if header.image.is_some() {
            &*header
        } else {
            &default
        };
        if !numbers.all(|one| one.is(applies)) {
            return refuse(
                parameter,
                "an image header has the size, components and formats of each codestream that it \
                 is of, and one format for all components when they have one",
            );
        }
        Ok(added)
    };

    let mut own = contents.codestream_headers.clone();
    let mut needed = !own.is_empty()
        || !contents.extensions.is_empty()
        || contents
            .metadata
            .iter()
            .any(|one| matches!(one.place, JpxMetadataPlace::CodestreamHeader(_)));
    own.resize(top, JpxCodestreamHeader::default());
    for (index, header) in own.iter_mut().enumerate() {
        let place = JpxMetadataPlace::CodestreamHeader(index);
        needed |= complete(
            header,
            place,
            "codestream_headers",
            &mut core::iter::once(index),
        )?;
    }
    if !needed {
        own.clear();
    }
    let mut extended = Vec::new();
    let mut next = top;
    for (index, one) in contents.extensions.iter().enumerate() {
        let count = one.codestream_headers.len();
        let mut headers = one.codestream_headers.clone();
        // No more than there are codestreams, unless none is repeated.
        let after = next
            + if count == 0 {
                0
            } else {
                count * one.repetitions as usize
            };
        for (position, header) in headers.iter_mut().enumerate() {
            let place = JpxMetadataPlace::ExtensionCodestreamHeader {
                extension: index,
                header: position,
            };
            let mut numbers = (next + position..after).step_by(count);
            complete(header, place, "extensions", &mut numbers)?;
        }
        next = after;
        extended.push(headers);
    }
    Ok(CodestreamHeaders {
        default,
        own,
        extended,
    })
}

const WITHOUT_IMAGE: &str = "the formats of components are stated with the image header that says \
                             that they differ";

/// Check what the caller's image header says beside what the codestream is:
/// M.11.5.1 (pages 189 to 191).
fn check_image(image: &JpxImageHeader, rights: bool, parameter: &'static str) -> Result<()> {
    if image.intellectual_property != rights {
        return refuse(
            parameter,
            "an image header states intellectual property rights when a metadata box does, and \
             only then",
        );
    }
    if image.compression_type != 7 {
        return Err(unsupported(
            UnsupportedFeature::InputFormat,
            format!(
                "a codestream of compression type {} is not written: only JPEG 2000, type 7, is",
                image.compression_type
            ),
        ));
    }
    Ok(())
}
