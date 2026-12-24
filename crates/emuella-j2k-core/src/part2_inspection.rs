//! Inspection of codestreams that signal ISO/IEC 15444-2 extensions.
//!
//! A codestream that uses such an extension does not pass the Part 1 parse
//! that the other routes start with, so inspection describes it from the
//! typed Part 2 signalling instead.

use super::*;
use crate::codestream::part2::{self, Part2CodingStyle, Part2SegmentContent, Part2Signalling};

pub use crate::codestream::part2::Part2Extension;

/// The most marker segments that [`Part2Info::segments`] describes. A
/// description is longer than the shortest segment.
const MAX_DESCRIBED_SEGMENTS: usize = 1024;

/// What a codestream signals under ISO/IEC 15444-2:2021 Annex A.
///
/// Reported when Rsiz signals that part. A codestream can declare an
/// extension without using it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Part2Info {
    /// Extensions that the capability bits of Rsiz declare.
    pub declared: Vec<Part2Extension>,
    /// Extensions that the marker segments use.
    pub used: Vec<Part2Extension>,
    /// Components of the reconstructed image, when a multiple component
    /// transformation makes them differ from those that are coded.
    pub reconstructed_components: Option<u16>,
    /// The number of marker segments of the kinds that Part 2 defines or
    /// extends. Fewer are described when there are more than 1024.
    pub segment_count: usize,
    /// Those marker segments, the main header first. A series that defines
    /// one array or stage is one entry.
    pub segments: Vec<Part2MarkerSegment>,
}

/// One marker segment of [`Part2Info`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Part2MarkerSegment {
    /// The standard's marker symbol, such as `MCT`.
    pub marker: String,
    /// The marker code.
    pub code: u16,
    /// The tile whose header holds the segment, or `None` for the main header.
    pub tile_index: Option<u16>,
    /// Human-readable summary, not a stable parsing contract.
    pub description: String,
}

/// The Part 2 signalling of a codestream that the Part 1 parse accepts, so
/// that at most declares extensions.
pub(super) fn declared_info(
    codestream: &codestream::Codestream,
    bytes: &[u8],
) -> Result<Option<Part2Info>> {
    if codestream.siz.capabilities & 0x8000 == 0 {
        return Ok(None);
    }
    match part2::parse_part2_signalling(bytes) {
        Ok(signalling) => Ok(signalling.map(|signalling| info(&signalling))),
        Err(error) if error.is_allocation_failure() => Err(allocation_failed()),
        // The Part 1 parse made the same walk and found nothing to refuse.
        Err(_) => Ok(None),
    }
}

/// Whether `metadata` comes from [`inspect`], which applies the output
/// sample limit itself.
pub(super) fn describes(metadata: &Metadata) -> bool {
    metadata
        .codestream
        .as_ref()
        .and_then(|codestream| codestream.part2.as_ref())
        .is_some_and(|part2| !part2.used.is_empty())
}

/// Describe a raw codestream that uses a Part 2 extension.
///
/// Fails as the Part 1 parse did, with `refusal`, when the codestream does
/// not signal Part 2.
pub(super) fn inspect(
    input: &[u8],
    options: &InspectOptions,
    refusal: codestream::CodestreamError,
) -> Result<Metadata> {
    let signalling = part2::parse_part2_signalling(input)
        .map_err(map_codestream_error)?
        .ok_or_else(|| map_codestream_error(refusal))?;
    if let Some(maximum) = options.limits.lowered_max_output_samples()? {
        check_output_sample_limit(Some(output_samples(&signalling)), maximum)?;
    }
    let info = info(&signalling);
    let support = if options.classify_support {
        match part2_decode::open_signalled(input, &signalling) {
            Ok(Some(_)) => SupportStatus::Supported,
            Ok(None) => {
                let names: Vec<_> = info.used.iter().map(|extension| extension.name()).collect();
                SupportStatus::Unsupported {
                    feature: UnsupportedFeature::MarkerSegment,
                    detail: alloc::format!(
                        "the codestream uses ISO/IEC 15444-2 extensions that are not implemented: {}",
                        names.join(", ")
                    ),
                }
            }
            Err(J2kError::Unsupported { feature, detail }) => {
                SupportStatus::Unsupported { feature, detail }
            }
            Err(error) => return Err(error),
        }
    } else {
        SupportStatus::Unknown {
            detail: "support classification was not requested".into(),
        }
    };
    let siz = &signalling.siz;
    let styles = || {
        core::iter::once(&signalling.main)
            .chain(&signalling.tile_parts)
            .flat_map(|header| &header.segments)
            .filter_map(|segment| match &segment.content {
                Part2SegmentContent::CodingStyle(style) => Some(style),
                _ => None,
            })
    };
    let (format, entropy_coder) = match signalling.kind {
        codestream::CodestreamKind::J2k => (InputFormat::J2kCodestream, EntropyCoder::ClassicTier1),
        codestream::CodestreamKind::Htj2k => {
            (InputFormat::Htj2kCodestream, EntropyCoder::HtBlockCoding)
        }
    };
    Ok(Metadata {
        format,
        image: image(&signalling),
        codestream: Some(CodestreamInfo {
            kind: CodestreamKind::from_codestream(signalling.kind),
            tile_grid: Some(TileGrid {
                tile_width: siz.tile_width,
                tile_height: siz.tile_height,
                tile_origin_x: siz.tile_origin_x,
                tile_origin_y: siz.tile_origin_y,
            }),
            progression_order: uniform(styles().filter_map(|style| style.progression))
                .and_then(progression_order),
            transform: uniform(styles().map(|style: &Part2CodingStyle| style.wavelet))
                .and_then(transform),
            entropy_coder: Some(entropy_coder),
            part2: Some(info),
        }),
        container: None,
        support,
        records: Vec::new(),
    })
}

fn info(signalling: &Part2Signalling) -> Part2Info {
    let (segments, segment_count) = signalling.describe(MAX_DESCRIBED_SEGMENTS);
    Part2Info {
        declared: signalling.declared().collect(),
        used: signalling.uses.iter().map(|used| used.extension).collect(),
        reconstructed_components: signalling
            .component_depths()
            .and_then(|depths| u16::try_from(depths.len()).ok()),
        segment_count,
        segments: segments
            .into_iter()
            .map(|segment| Part2MarkerSegment {
                marker: segment.name.into(),
                code: segment.code,
                tile_index: segment.tile_index,
                description: segment.description,
            })
            .collect(),
    }
}

/// The decoded image. Its component count and depths come from CBD and NLT
/// when they apply (ISO/IEC 15444-2 J.2.1 and K.1.2), otherwise from SIZ.
fn image(signalling: &Part2Signalling) -> Option<ImageInfo> {
    let siz = &signalling.siz;
    let formats: Vec<_> = signalling
        .decoded_depths()
        .iter()
        .map(|depth| (depth.bits_per_sample, depth.signed))
        .collect();
    planar_image_info(
        siz.reference_grid_width.checked_sub(siz.image_origin_x)?,
        siz.reference_grid_height.checked_sub(siz.image_origin_y)?,
        &formats,
    )
}

/// The samples of the smallest full decode. The components that a multiple
/// component transformation creates have at least the smallest coded grid.
fn output_samples(signalling: &Part2Signalling) -> u64 {
    let siz = &signalling.siz;
    let extent = |end: u32, origin: u32, step: u8| {
        let step = u32::from(step.max(1));
        u64::from(end.div_ceil(step).saturating_sub(origin.div_ceil(step)))
    };
    let samples = |component: &codestream::ComponentParameters| {
        extent(
            siz.reference_grid_width,
            siz.image_origin_x,
            component.horizontal_separation,
        )
        .saturating_mul(extent(
            siz.reference_grid_height,
            siz.image_origin_y,
            component.vertical_separation,
        ))
    };
    match signalling.component_depths() {
        Some(depths) => {
            let smallest = siz.components.iter().map(samples).min().unwrap_or(0);
            smallest.saturating_mul(u64::try_from(depths.len()).unwrap_or(u64::MAX))
        }
        None => siz
            .components
            .iter()
            .map(samples)
            .fold(0, u64::saturating_add),
    }
}

fn uniform<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

fn progression_order(progression: part2::Part2Progression) -> Option<ProgressionOrder> {
    Some(match progression {
        part2::Part2Progression::Lrcp => ProgressionOrder::Lrcp,
        part2::Part2Progression::Rlcp => ProgressionOrder::Rlcp,
        part2::Part2Progression::Rpcl => ProgressionOrder::Rpcl,
        part2::Part2Progression::Pcrl => ProgressionOrder::Pcrl,
        part2::Part2Progression::Cprl => ProgressionOrder::Cprl,
        _ => return None,
    })
}

fn transform(wavelet: part2::Part2WaveletReference) -> Option<WaveletTransform> {
    match wavelet {
        part2::Part2WaveletReference::Irreversible97 => Some(WaveletTransform::Irreversible97),
        part2::Part2WaveletReference::Reversible53 => Some(WaveletTransform::Reversible53),
        _ => None,
    }
}
