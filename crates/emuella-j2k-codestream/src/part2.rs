//! Typed parsing of ISO/IEC 15444-2:2021 signalling.
//!
//! Annex A of Part 2 adds capability bits to Rsiz, a `Ccap^2` field, thirteen
//! marker segments and new values or fields in SOT, COD, COC, QCD, QCC, RGN
//! and POC. This module walks the headers of a codestream whose Rsiz signals
//! Part 2, parses all of them into bounded types, and records which extensions
//! the codestream uses. `refuse_used_extensions` is the gate that every
//! Part 1 parse of such a codestream passes; it names an extension in use. The
//! general source path passes `admit_decoded` instead, which lets through a
//! codestream whose only extensions are those that the private
//! `component_transform`, `point_transform`, `dc_offset`, `quantiser`,
//! `decomposition`, `kernel`, `precinct_quantiser`, `block_coder` and
//! `visual_masking` modules resolve, and precinct lengths, which
//! `precinct_length` checks.
//!
//! A codestream whose Rsiz does not signal Part 2 is never walked. The
//! readings chosen where Annex A misprints a field are recorded in
//! `docs/part2-signalling.md`.

use super::{HeaderList, HeaderMap, filled};
use alloc::string::String;
use alloc::vec::Vec;

use super::source::{CodestreamSource, SliceSource};
use super::{
    CapabilityMarker, CodestreamError, CodestreamKind, Marker, MarkerSegment,
    Part1SourceIndexLimits, Result, SizMarker, TilePartState, UnsupportedConstruct, checked_slice,
    invalid, parse_cap, parse_corresponding_profile, parse_profile_words, parse_siz, parse_sot,
    set_once, unsupported, validate_main_header_signalling, validate_siz,
};

pub(crate) mod block_coder;
pub(crate) mod component_transform;
pub(crate) mod dc_offset;
pub(crate) mod decomposition;
mod describe;
pub(crate) mod kernel;
pub(crate) mod point_transform;
pub(crate) mod precinct_length;
pub(crate) mod precinct_quantiser;
pub(crate) mod quantiser;
#[cfg(test)]
mod sample_tests;
pub(crate) mod segments;
#[cfg(test)]
mod tests;
pub(crate) mod trellis;
#[cfg(test)]
mod trellis_tests;
pub(crate) mod visual_masking;
#[cfg(test)]
mod visual_masking_tests;

pub use segments::{
    Part2ArrayKind, Part2AtkStep, Part2CodingStyle, Part2ComponentDepth, Part2ComponentTransform,
    Part2Decomposition, Part2Elements, Part2Kernel, Part2McCollection, Part2McOperator,
    Part2NonLinearity, Part2PrecinctLengths, Part2PrecinctQuantisation, Part2Progression,
    Part2ProgressionChange, Part2Quantisation, Part2QuantisationStyle, Part2RegionOfInterest,
    Part2RegionShape, Part2SegmentContent, Part2VisualMasking, Part2WaveletReference,
};

/// Rsiz bit 15: the codestream uses ISO/IEC 15444-2 (Table A.2, PDF page 27).
pub(crate) const PART2_RSIZ_BIT: u16 = 0x8000;
/// Rsiz bit 8: the codestream may use multiple component transforms.
const COMPONENT_TRANSFORM_RSIZ_BIT: u16 = 0x0100;
/// Rsiz bit 5: the codestream may use arbitrary decomposition styles.
const ARBITRARY_DECOMPOSITION_RSIZ_BIT: u16 = 0x0020;
/// Rsiz bits 7 and 6: the codestream may use whole-sample symmetric kernels,
/// and arbitrary ones.
const SYMMETRIC_KERNEL_RSIZ_BIT: u16 = 0x0080;
const ARBITRARY_KERNEL_RSIZ_BIT: u16 = 0x0040;
const KERNEL_RSIZ_BITS: u16 = SYMMETRIC_KERNEL_RSIZ_BIT | ARBITRARY_KERNEL_RSIZ_BIT;
/// Rsiz bits 13 and 12, which Table A.2 requires to be zero.
const RESERVED_RSIZ_BITS: u16 = 0x3000;
/// Ccap^2 bits 15 and 14 (Table A.49, PDF page 51).
const CCAP2_BLOCK_CODER: u16 = 0x8000;
const CCAP2_PRCL: u16 = 0x4000;

/// An extension that ISO/IEC 15444-2:2021 lets a codestream signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Part2Extension {
    /// Annex J: array-based and wavelet-based multiple component transforms.
    MultipleComponentTransform,
    /// Annex K: gamma, look-up table and sign-magnitude point transforms.
    NonLinearPointTransform,
    /// Annex B: a variable DC offset.
    VariableDcOffset,
    /// Annex C: a variable scalar quantisation deadzone.
    VariableScalarQuantisation,
    /// Annex D: trellis coded quantisation.
    TrellisCodedQuantisation,
    /// Annex E: visual masking.
    VisualMasking,
    /// Annex F: arbitrary decomposition of tile-components.
    ArbitraryDecomposition,
    /// Annex G: whole-sample symmetric transformation kernels.
    WholeSampleSymmetricKernel,
    /// Annex H: arbitrary transformation kernels.
    ArbitraryKernel,
    /// Annex I: the single sample overlap transform.
    SingleSampleOverlap,
    /// Annex I: a code-block anchor other than the origin.
    CodeBlockAnchor,
    /// Annex L: regions of interest of a signalled shape.
    ArbitraryRegionOfInterest,
    /// A.3.11 and A.3.12: quantisation that differs between precincts.
    PrecinctDependentQuantisation,
    /// Annex P: a modified start of the arithmetic coding bypass.
    BlockCoderExtensions,
    /// Table A.7bis: position-resolution level-component-layer progression.
    PrclProgression,
    /// A.3.14: precinct lengths in tile-part headers.
    PrecinctLengths,
    /// An Rsiz bit that ISO/IEC 15444-2:2021 reserves.
    ReservedCapability,
}

impl core::fmt::Display for Part2Extension {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(self.name())
    }
}

impl Part2Extension {
    /// The extension that each defined Rsiz bit declares (Table A.2).
    const RSIZ_BITS: [(u16, Self); 12] = [
        (0x0100, Self::MultipleComponentTransform),
        (0x0200, Self::NonLinearPointTransform),
        (0x0001, Self::VariableDcOffset),
        (0x0002, Self::VariableScalarQuantisation),
        (0x0004, Self::TrellisCodedQuantisation),
        (0x0008, Self::VisualMasking),
        (0x0020, Self::ArbitraryDecomposition),
        (0x0080, Self::WholeSampleSymmetricKernel),
        (0x0040, Self::ArbitraryKernel),
        (0x0010, Self::SingleSampleOverlap),
        (0x0400, Self::ArbitraryRegionOfInterest),
        (0x0800, Self::PrecinctDependentQuantisation),
    ];

    /// A short English name for diagnostics.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::MultipleComponentTransform => "multiple component transformation",
            Self::NonLinearPointTransform => "non-linear point transformation",
            Self::VariableDcOffset => "variable DC offset",
            Self::VariableScalarQuantisation => "variable scalar quantisation",
            Self::TrellisCodedQuantisation => "trellis coded quantisation",
            Self::VisualMasking => "visual masking",
            Self::ArbitraryDecomposition => "arbitrary decomposition style",
            Self::WholeSampleSymmetricKernel => "whole-sample symmetric transformation kernel",
            Self::ArbitraryKernel => "arbitrary transformation kernel",
            Self::SingleSampleOverlap => "single sample overlap",
            Self::CodeBlockAnchor => "code-block anchor placement",
            Self::ArbitraryRegionOfInterest => "arbitrarily shaped region of interest",
            Self::PrecinctDependentQuantisation => "precinct-dependent quantisation",
            Self::BlockCoderExtensions => "block coder extensions",
            Self::PrclProgression => "position-resolution level-component-layer progression",
            Self::PrecinctLengths => "precinct length marker segments",
            Self::ReservedCapability => "reserved Rsiz capability",
        }
    }

    /// The refusal a decoder reports for this extension.
    pub(crate) fn refusal(self) -> &'static str {
        match self {
            Self::MultipleComponentTransform => {
                "the Part 2 multiple component transformation (ISO/IEC 15444-2 Annex J) is decoded from a raw codestream by the general path alone"
            }
            Self::NonLinearPointTransform => {
                "the Part 2 non-linear point transformation (ISO/IEC 15444-2 Annex K) is decoded from a raw codestream by the general path alone"
            }
            Self::VariableDcOffset => {
                "the Part 2 variable DC offset (ISO/IEC 15444-2 Annex B) is decoded from a raw codestream by the general path alone"
            }
            Self::VariableScalarQuantisation => {
                "Part 2 variable scalar quantisation (ISO/IEC 15444-2 Annex C) is decoded from a raw codestream by the general path alone"
            }
            Self::TrellisCodedQuantisation => {
                "Part 2 trellis coded quantisation (ISO/IEC 15444-2 Annex D) is decoded from a raw codestream by the general path alone"
            }
            Self::VisualMasking => {
                "Part 2 visual masking (ISO/IEC 15444-2 Annex E) is decoded from a raw codestream by the general path alone"
            }
            Self::ArbitraryDecomposition => {
                "a Part 2 arbitrary decomposition style (ISO/IEC 15444-2 Annex F) is decoded from a raw codestream by the general path alone"
            }
            Self::WholeSampleSymmetricKernel => {
                "a Part 2 whole-sample symmetric transformation kernel (ISO/IEC 15444-2 Annex G) is decoded from a raw codestream by the general path alone"
            }
            Self::ArbitraryKernel => {
                "a Part 2 arbitrary transformation kernel (ISO/IEC 15444-2 Annex H) is not implemented"
            }
            Self::SingleSampleOverlap => {
                "Part 2 single sample overlap (ISO/IEC 15444-2 Annex I) is not implemented"
            }
            Self::CodeBlockAnchor => {
                "Part 2 code-block anchor placement (ISO/IEC 15444-2 Annex I) is not implemented"
            }
            Self::ArbitraryRegionOfInterest => {
                "a Part 2 arbitrarily shaped region of interest (ISO/IEC 15444-2 Annex L) is not implemented"
            }
            Self::PrecinctDependentQuantisation => {
                "Part 2 precinct-dependent quantisation (ISO/IEC 15444-2 A.3.11 and A.3.12) is decoded from a raw codestream by the general path alone"
            }
            Self::BlockCoderExtensions => {
                "Part 2 block coder extensions (ISO/IEC 15444-2 Annex P) are decoded from a raw codestream by the general path alone"
            }
            Self::PrclProgression => {
                "the Part 2 position-resolution level-component-layer progression (ISO/IEC 15444-2 Table A.7bis) is not implemented"
            }
            Self::PrecinctLengths => {
                "a raw codestream with Part 2 precinct length marker segments (ISO/IEC 15444-2 A.3.14) is decoded by the general path alone"
            }
            Self::ReservedCapability => {
                "Rsiz sets a capability bit that ISO/IEC 15444-2 reserves (Table A.2)"
            }
        }
    }
}

impl Part2Extension {
    /// The refusal of a codestream whose Rsiz declares this extension first
    /// and whose headers use none.
    fn unused_refusal(self) -> &'static str {
        macro_rules! unused {
            ($name:literal) => {
                concat!(
                    "Rsiz declares the Part 2 extension ",
                    $name,
                    " and no marker segment uses it: such a codestream is decoded only where it has the structure of a Part 1 baseline profile"
                )
            };
        }
        match self {
            Self::MultipleComponentTransform => unused!("multiple component transformation"),
            Self::NonLinearPointTransform => unused!("non-linear point transformation"),
            Self::VariableDcOffset => unused!("variable DC offset"),
            Self::VariableScalarQuantisation => unused!("variable scalar quantisation"),
            Self::TrellisCodedQuantisation => unused!("trellis coded quantisation"),
            Self::VisualMasking => unused!("visual masking"),
            Self::ArbitraryDecomposition => unused!("arbitrary decomposition style"),
            Self::WholeSampleSymmetricKernel => {
                unused!("whole-sample symmetric transformation kernel")
            }
            Self::ArbitraryKernel => unused!("arbitrary transformation kernel"),
            Self::SingleSampleOverlap => unused!("single sample overlap"),
            Self::CodeBlockAnchor => unused!("code-block anchor placement"),
            Self::ArbitraryRegionOfInterest => unused!("arbitrarily shaped region of interest"),
            Self::PrecinctDependentQuantisation => unused!("precinct-dependent quantisation"),
            Self::BlockCoderExtensions => unused!("block coder extensions"),
            Self::PrclProgression => {
                unused!("position-resolution level-component-layer progression")
            }
            Self::PrecinctLengths => unused!("precinct length marker segments"),
            Self::ReservedCapability => unused!("reserved Rsiz capability"),
        }
    }
}

/// The extensions that `rsiz` declares, whether or not the headers use them.
pub(crate) fn declared_extensions(rsiz: u16) -> impl Iterator<Item = Part2Extension> {
    let signalled = rsiz & PART2_RSIZ_BIT != 0;
    Part2Extension::RSIZ_BITS
        .into_iter()
        .filter(move |(bit, _)| signalled && rsiz & bit != 0)
        .map(|(_, extension)| extension)
        .chain(
            (signalled && rsiz & RESERVED_RSIZ_BITS != 0)
                .then_some(Part2Extension::ReservedCapability),
        )
}

/// The first place where the headers use one extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part2Use {
    pub extension: Part2Extension,
    pub marker: Marker,
    pub offset: usize,
}

/// One parsed marker segment that carries Part 2 content.
#[derive(Debug, Clone, PartialEq)]
pub struct Part2Segment {
    pub marker: Marker,
    pub offset: usize,
    pub content: Part2SegmentContent,
}

/// The retained marker segments of the main header or one tile-part header.
#[derive(Debug, Clone, PartialEq)]
pub struct Part2Header {
    /// The tile, or `None` for the main header.
    pub tile_index: Option<u16>,
    /// TPsot, which is 16 bits wide with precinct-dependent quantisation.
    pub tile_part_index: u16,
    pub segments: Vec<Part2Segment>,
}

/// The headers of a codestream whose Rsiz signals ISO/IEC 15444-2.
#[derive(Debug, Clone, PartialEq)]
pub struct Part2Signalling {
    pub siz: SizMarker,
    pub kind: CodestreamKind,
    pub capability: Option<CapabilityMarker>,
    pub main: Part2Header,
    /// Tile-part headers that hold at least one retained marker segment.
    pub tile_parts: Vec<Part2Header>,
    /// Each extension that the headers use, at its first use, in the order of
    /// [`Part2Extension`].
    pub uses: Vec<Part2Use>,
}

/// The description that inspection gives of a marker segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part2SegmentDescription {
    pub code: u16,
    pub name: &'static str,
    pub tile_index: Option<u16>,
    pub description: String,
}

impl Part2Signalling {
    /// The extensions that Rsiz declares (Table A.2).
    pub fn declared(&self) -> impl Iterator<Item = Part2Extension> {
        declared_extensions(self.siz.capabilities)
    }

    /// The bit depths that a CBD marker segment gives the reconstructed image
    /// components, which replace those of SIZ (ISO/IEC 15444-2 J.2.1).
    #[must_use]
    pub fn component_depths(&self) -> Option<&[Part2ComponentDepth]> {
        self.main
            .segments
            .iter()
            .find_map(|segment| match &segment.content {
                Part2SegmentContent::ComponentBitDepths(depths) => Some(depths.as_slice()),
                _ => None,
            })
    }

    /// Whether the headers use the multiple component transformation.
    pub(crate) fn uses_component_transforms(&self) -> bool {
        self.uses
            .iter()
            .any(|used| used.extension == Part2Extension::MultipleComponentTransform)
    }

    /// The bit depths of the decoded image components: those of
    /// [`Self::component_depths`] or SIZ, replaced where an NLT marker
    /// segment of the main header transforms a component (K.1.2).
    #[must_use]
    pub fn decoded_depths(&self) -> Vec<Part2ComponentDepth> {
        let mut depths = self.component_depths().map_or_else(
            || {
                self.siz
                    .components
                    .iter()
                    .map(|component| Part2ComponentDepth {
                        bits_per_sample: component.bits_per_sample,
                        signed: component.signed,
                    })
                    .collect()
            },
            <[_]>::to_vec,
        );
        let reconstructed = depths.clone();
        // An NLT for one component overrides one for all components.
        for for_component in [false, true] {
            for segment in &self.main.segments {
                let Part2SegmentContent::NonLinearity {
                    component,
                    depth,
                    transform,
                } = &segment.content
                else {
                    continue;
                };
                let targets = match component {
                    Some(index) if for_component => {
                        usize::from(*index)..usize::from(*index).saturating_add(1)
                    }
                    None if !for_component => 0..depths.len(),
                    _ => continue,
                };
                for index in targets {
                    if let (Some(decoded), Some(before)) =
                        (depths.get_mut(index), reconstructed.get(index))
                    {
                        *decoded = if *transform == Part2NonLinearity::None {
                            *before
                        } else {
                            *depth
                        };
                    }
                }
            }
        }
        depths
    }

    /// Descriptions of at most `limit` marker segments, and the number of
    /// marker segments there are.
    #[must_use]
    pub fn describe(&self, limit: usize) -> (Vec<Part2SegmentDescription>, usize) {
        let segments = || {
            core::iter::once(&self.main)
                .chain(&self.tile_parts)
                .flat_map(|header| {
                    header
                        .segments
                        .iter()
                        .map(move |segment| (header.tile_index, segment))
                })
        };
        (
            segments()
                .take(limit)
                .map(|(tile_index, segment)| describe::segment(tile_index, segment))
                .collect(),
            segments().count(),
        )
    }
}

/// Whether `input` starts with SOC, SIZ and an Rsiz that signals Part 2.
fn signals_part2(input: &[u8]) -> bool {
    input.starts_with(&[0xff, 0x4f, 0xff, 0x51])
        && input
            .get(6)
            .is_some_and(|high| u16::from(*high) << 8 & PART2_RSIZ_BIT != 0)
}

/// Parse the ISO/IEC 15444-2 signalling of a codestream, or return `None`
/// when its Rsiz does not signal Part 2.
///
/// Every header is walked and every Part 2 marker segment and extended field
/// is validated; packet data is skipped by length.
pub fn parse_part2_signalling(input: &[u8]) -> Result<Option<Part2Signalling>> {
    if !signals_part2(input) {
        return Ok(None);
    }
    walk_headers(&SliceSource::new(input), None).map(Some)
}

/// Refuse a codestream that uses a Part 2 extension, naming the first one
/// that no path decodes, or otherwise the first one.
///
/// Called by every Part 1 parse once SIZ is read with Rsiz bit 15 set. A
/// codestream that only declares extensions passes: its headers hold nothing
/// that Part 1 does not define.
pub(crate) fn refuse_used_extensions(
    source: &dyn CodestreamSource,
    limits: Option<Part1SourceIndexLimits>,
) -> Result<()> {
    let uses = walk_headers(source, limits)?.uses;
    match undecoded_use(&uses).or(uses.first()) {
        Some(used) => Err(use_refusal(used)),
        None => Ok(()),
    }
}

/// The first use of an extension that [`admit_decoded`] refuses.
fn undecoded_use(uses: &[Part2Use]) -> Option<&Part2Use> {
    uses.iter().find(|used| {
        !matches!(
            used.extension,
            Part2Extension::MultipleComponentTransform
                | Part2Extension::NonLinearPointTransform
                | Part2Extension::VariableDcOffset
                | Part2Extension::VariableScalarQuantisation
                | Part2Extension::TrellisCodedQuantisation
                | Part2Extension::ArbitraryDecomposition
                | Part2Extension::WholeSampleSymmetricKernel
                | Part2Extension::PrecinctLengths
                | Part2Extension::PrecinctDependentQuantisation
                | Part2Extension::BlockCoderExtensions
                | Part2Extension::VisualMasking
        )
    })
}

fn use_refusal(used: &Part2Use) -> CodestreamError {
    unsupported(
        Some(used.offset),
        Some(used.marker),
        UnsupportedConstruct::Part2Capabilities,
        used.extension.refusal(),
    )
}

/// The signalling of a codestream whose only extensions are the multiple
/// component transformation, the non-linear point transformation, variable DC
/// offsets, variable scalar quantisation, trellis coded quantisation,
/// arbitrary decomposition, whole-sample symmetric kernels, precinct lengths,
/// precinct-dependent quantisation, the block coder extensions and visual
/// masking, for the path that decodes them, or `None` when the headers use no
/// extension. Any other extension is refused by name.
pub(crate) fn admit_decoded(
    source: &dyn CodestreamSource,
    limits: Option<Part1SourceIndexLimits>,
) -> Result<Option<Part2Signalling>> {
    let signalling = walk_headers(source, limits)?;
    match undecoded_use(&signalling.uses) {
        Some(other) => Err(use_refusal(other)),
        None => Ok((!signalling.uses.is_empty()).then_some(signalling)),
    }
}

/// Whether `marker` starts a segment of an extension that
/// [`admit_decoded`] lets through.
pub(crate) fn is_decoded_segment(marker: Marker) -> bool {
    matches!(
        marker,
        segments::NLT
            | segments::DCO
            | segments::DFS
            | segments::ADS
            | segments::ATK
            | segments::RLT
            | segments::QPD
            | segments::QPC
            | segments::VMS
    ) || component_transform::is_segment(marker)
}

/// Whether `marker` starts a DFS or ADS marker segment.
pub(crate) fn is_decomposition_segment(marker: Marker) -> bool {
    matches!(marker, segments::DFS | segments::ADS)
}

/// Whether `marker` starts an ATK marker segment.
pub(crate) fn is_kernel_segment(marker: Marker) -> bool {
    marker == segments::ATK
}

/// Whether `marker` starts a QPD or QPC marker segment.
pub(crate) fn is_precinct_quantisation_segment(marker: Marker) -> bool {
    matches!(marker, segments::QPD | segments::QPC)
}

/// Whether `capability` is present and declares no part but Part 2.
pub(crate) fn declares_only_part2(capability: Option<&CapabilityMarker>) -> bool {
    capability.is_some_and(|capability| capability.parameters.iter().all(|item| item.index == 2))
}

/// The marker segments of each header that `markers` of `input` hold: those of
/// the main header, with `None`, and then those of each tile-part, with its
/// SOT.
fn headers<'a>(
    input: &'a [u8],
    markers: &'a [MarkerSegment],
) -> impl Iterator<Item = Result<(Option<TilePartState>, &'a [MarkerSegment])>> {
    let starts = markers
        .iter()
        .filter(|segment| segment.marker == Marker::Sot);
    core::iter::once(None)
        .chain(starts.map(Some))
        .zip(markers.split(|segment| segment.marker == Marker::Sot))
        .map(|(sot, segments)| {
            let tile_part = sot
                .map(|sot| {
                    let payload = checked_slice(input, sot.data_offset, sot.data_len)?;
                    parse_sot(payload, sot.offset)
                })
                .transpose()?;
            Ok((tile_part, segments))
        })
}

/// Whether `codestream` signals Part 2 and holds a DFS or ADS marker segment,
/// so that its sub-bands may differ from those of Part 1. Only the path that
/// decodes such a codestream knows its packets.
pub(crate) fn may_use_decompositions(codestream: &crate::Codestream) -> bool {
    codestream.siz.capabilities & PART2_RSIZ_BIT != 0
        && codestream
            .markers
            .iter()
            .any(|segment| is_decomposition_segment(segment.marker))
}

/// Whether COD may select the component transforms of Table A.8, which it can
/// only when Rsiz declares them.
pub(crate) fn declares_component_transforms(rsiz: u16) -> bool {
    let declared = PART2_RSIZ_BIT | COMPONENT_TRANSFORM_RSIZ_BIT;
    rsiz & declared == declared
}

/// Refuse, by name, the first extension that `rsiz` declares, for a codestream
/// that uses none.
pub(crate) fn declared_refusal(rsiz: u16) -> &'static str {
    declared_extensions(rsiz).min().map_or(
        "Part 2 capabilities are outside the general Part 1 path",
        Part2Extension::unused_refusal,
    )
}

struct HeaderReader<'a> {
    source: &'a dyn CodestreamSource,
    len: u64,
    limits: Option<Part1SourceIndexLimits>,
    header_bytes: usize,
    markers: usize,
}

/// A marker and, when it starts a segment, the segment's payload.
struct RawSegment {
    marker: Marker,
    offset: usize,
    payload: Vec<u8>,
    next: u64,
}

impl HeaderReader<'_> {
    fn read(&self, offset: u64, destination: &mut [u8]) -> Result<()> {
        let needed = destination.len();
        let remaining = self.len.saturating_sub(offset);
        if remaining < needed as u64 {
            return Err(CodestreamError::TruncatedInput {
                offset: position(offset)?,
                needed,
                remaining: position(remaining)?,
            });
        }
        self.source.read_exact_at(offset, destination)?;
        Ok(())
    }

    fn code(&self, offset: u64) -> Result<Marker> {
        let mut bytes = [0; 2];
        self.read(offset, &mut bytes)?;
        if bytes[0] != 0xff {
            return Err(invalid(
                Some(position(offset)?),
                None,
                "expected a marker prefix byte",
            ));
        }
        Ok(Marker::from_code(u16::from_be_bytes(bytes)))
    }

    /// Read the marker at `offset` and its segment. `Vec` storage is bounded
    /// by the 16-bit segment length and is allocated only when the source
    /// holds that many bytes.
    fn segment(&mut self, offset: u64) -> Result<RawSegment> {
        let marker = self.code(offset)?;
        let marker_offset = position(offset)?;
        let mut next = offset + 2;
        let mut payload = Vec::new();
        if marker.has_segment() {
            let mut length = [0; 2];
            self.read(next, &mut length)?;
            let length = usize::from(u16::from_be_bytes(length));
            let data_len = length.checked_sub(2).ok_or(invalid(
                Some(marker_offset),
                Some(marker),
                "marker segment length must include its length field",
            ))?;
            next += 2;
            self.retain(4 + data_len)?;
            let remaining = self.len.saturating_sub(next);
            if remaining < data_len as u64 {
                return Err(CodestreamError::TruncatedInput {
                    offset: position(next)?,
                    needed: data_len,
                    remaining: position(remaining)?,
                });
            }
            payload = filled(data_len, 0)?;
            self.read(next, &mut payload)?;
            next += data_len as u64;
        } else {
            self.retain(2)?;
        }
        Ok(RawSegment {
            marker,
            offset: marker_offset,
            payload,
            next,
        })
    }

    fn retain(&mut self, bytes: usize) -> Result<()> {
        self.header_bytes = self
            .header_bytes
            .checked_add(bytes)
            .ok_or(CodestreamError::SizeOverflow)?;
        self.markers += 1;
        if let Some(limits) = self.limits {
            limits.check(self.header_bytes, self.markers, 0)?;
        }
        Ok(())
    }
}

fn position(offset: u64) -> Result<usize> {
    usize::try_from(offset).map_err(|_| CodestreamError::SizeOverflow)
}

/// The arrays, kernels and styles that one header defines, by index.
#[derive(Default)]
struct Definitions {
    kernels: HeaderMap<u8, ()>,
    decompositions: HeaderMap<u8, ()>,
    downsamplings: HeaderMap<u8, ()>,
    collections: HeaderMap<u8, ()>,
    /// The low ten bits of Imct: the array type above its index.
    arrays: HeaderMap<u16, ()>,
}

impl Definitions {
    fn extend(&mut self, header: &Part2Header) -> Result<()> {
        for segment in &header.segments {
            match &segment.content {
                Part2SegmentContent::Kernel(kernel) => {
                    self.kernels.insert_once(kernel.index, ())?;
                }
                Part2SegmentContent::DecompositionStyle { index, .. } => {
                    self.decompositions.insert_once(*index, ())?;
                }
                Part2SegmentContent::DownsamplingStyle { index, .. } => {
                    self.downsamplings.insert_once(*index, ())?;
                }
                Part2SegmentContent::ComponentCollections { index, .. } => {
                    self.collections.insert_once(*index, ())?;
                }
                Part2SegmentContent::TransformArray { index, kind, .. } => {
                    self.arrays.insert_once(array_key(*index, *kind), ())?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn array_key(index: u8, kind: Part2ArrayKind) -> u16 {
    (kind as u16) << 8 | u16::from(index)
}

/// What the walk keeps of a tile between its tile-parts.
#[derive(Default)]
struct TileState {
    observed: u32,
    /// The non-zero TNsot of the tile-parts so far.
    total: Option<u16>,
    /// The progressions that the tile's own headers set last.
    progressions: Progressions,
    /// Where the tile first holds an RLT marker segment.
    precinct_lengths: Option<usize>,
}

/// Collects one header's segments and enforces the counts that Annex A sets
/// for a header.
struct HeaderBuilder<'a> {
    context: &'a segments::Context<'a>,
    header: Part2Header,
    uses: &'a mut Vec<Part2Use>,
    seen: HeaderMap<(u16, u64), ()>,
    arrays: HeaderMap<u16, segments::Series>,
    collections: HeaderMap<u8, segments::Series>,
    lengths: Option<segments::LengthRun>,
}

impl<'a> HeaderBuilder<'a> {
    fn new(
        context: &'a segments::Context<'a>,
        uses: &'a mut Vec<Part2Use>,
        tile: Option<(u16, u16)>,
    ) -> Self {
        Self {
            context,
            header: Part2Header {
                tile_index: tile.map(|(index, _)| index),
                tile_part_index: tile.map_or(0, |(_, part)| part),
                segments: Vec::new(),
            },
            uses,
            seen: HeaderMap::default(),
            arrays: HeaderMap::default(),
            collections: HeaderMap::default(),
            lengths: None,
        }
    }

    fn push(&mut self, raw: &RawSegment) -> Result<()> {
        let Some(rule) = segments::placement(raw.marker) else {
            return Ok(());
        };
        let refusal = match (self.header.tile_index, self.header.tile_part_index) {
            (None, _) if !rule.main => Some("the marker segment is confined to tile-part headers"),
            (Some(_), _) if !rule.first_tile_part => {
                Some("the marker segment is confined to the main header")
            }
            (Some(_), 1..) if !rule.any_tile_part => {
                Some("the marker segment is confined to the first tile-part header of a tile")
            }
            _ => None,
        };
        if let Some(message) = refusal {
            return Err(invalid(Some(raw.offset), Some(raw.marker), message));
        }
        if rule.capability != 0 && self.context.rsiz & rule.capability == 0 {
            return Err(invalid(
                Some(raw.offset),
                Some(raw.marker),
                "the marker segment needs a capability that Rsiz does not declare",
            ));
        }
        let mut fields = segments::Fields::new(raw.marker, raw.offset, &raw.payload);
        let content = match raw.marker {
            segments::MCT => segments::transform_array(&mut fields, &mut self.arrays)?,
            segments::MCC => segments::component_collections(&mut fields, &mut self.collections)?,
            segments::RLT => {
                let lengths = segments::precinct_lengths(&mut fields, &mut self.lengths)?;
                Some(Part2SegmentContent::PrecinctLengths(lengths))
            }
            _ => Some(segments::parse(&mut fields, self.context)?),
        };
        let Some(content) = content else {
            return Ok(());
        };
        if let Some(key) = segments::uniqueness_key(&content)
            && !self.seen.insert_once((raw.marker.code(), key), ())?
        {
            return Err(invalid(
                Some(raw.offset),
                Some(raw.marker),
                "a header repeats a marker segment that it may hold once",
            ));
        }
        let mut noted = Ok(());
        segments::extensions(&content, &mut |extension| {
            if noted.is_ok() {
                noted = note_use(self.uses, extension, raw.marker, raw.offset);
            }
        });
        noted?;
        self.header.segments.try_append_one(Part2Segment {
            marker: raw.marker,
            offset: raw.offset,
            content,
        })
    }

    fn finish(self) -> Result<Part2Header> {
        for (marker, unfinished) in [
            (
                segments::MCT,
                self.arrays
                    .entries()
                    .filter(|(_, series)| !series.complete())
                    .min_by_key(|(key, _)| **key)
                    .map(|(_, series)| series),
            ),
            (
                segments::MCC,
                self.collections
                    .entries()
                    .filter(|(_, series)| !series.complete())
                    .min_by_key(|(key, _)| **key)
                    .map(|(_, series)| series),
            ),
        ] {
            if let Some(series) = unfinished {
                return Err(invalid(
                    Some(series.offset),
                    Some(marker),
                    "a series of marker segments ends before its last member",
                ));
            }
        }
        if let Some(run) = &self.lengths
            && !run.complete()
        {
            return Err(invalid(
                Some(run.next),
                Some(segments::RLT),
                "a tile-part header omits an RLT marker segment that its first one describes",
            ));
        }
        if let Some(run) = &self.lengths
            && !run.total_agrees()
        {
            return Err(invalid(
                Some(run.next),
                Some(segments::RLT),
                "the RLT marker segments of a tile-part header differ from the total size that its first one gives",
            ));
        }
        Ok(self.header)
    }
}

fn note_use(
    uses: &mut Vec<Part2Use>,
    extension: Part2Extension,
    marker: Marker,
    offset: usize,
) -> Result<()> {
    if let Err(index) = uses.binary_search_by_key(&extension, |used| used.extension) {
        uses.try_reserve(1)
            .map_err(|_| CodestreamError::allocation_failed())?;
        uses.insert(
            index,
            Part2Use {
                extension,
                marker,
                offset,
            },
        );
    }
    Ok(())
}

/// Walk every header, parse what Annex A of Part 2 defines or extends, and
/// check the segments against each other.
fn walk_headers(
    source: &dyn CodestreamSource,
    limits: Option<Part1SourceIndexLimits>,
) -> Result<Part2Signalling> {
    let mut reader = HeaderReader {
        source,
        len: source.len()?,
        limits,
        header_bytes: 2,
        markers: 0,
    };
    let mut uses = Vec::new();
    let raw = read_main_header(&mut reader, &mut uses)?;
    let context = segments::Context {
        rsiz: raw.siz.capabilities,
        ccap2: part2_capability(raw.capability.as_ref())?,
        siz: &raw.siz,
    };
    let mut builder = HeaderBuilder::new(&context, &mut uses, None);
    for segment in &raw.segments {
        builder.push(segment)?;
    }
    let main = builder.finish()?;
    for required in [Marker::Cod, Marker::Qcd] {
        if !main
            .segments
            .iter()
            .any(|segment| segment.marker == required)
        {
            return Err(invalid(
                None,
                Some(required),
                "main header must contain COD and QCD marker segments",
            ));
        }
    }
    let tile_parts = walk_tile_parts(
        &mut reader,
        raw.end,
        &context,
        &main,
        raw.packed_headers,
        &mut uses,
    )?;
    check_references(&raw.siz, &main, &tile_parts)?;
    Ok(Part2Signalling {
        siz: raw.siz,
        kind: raw.kind,
        capability: raw.capability,
        main,
        tile_parts,
        uses,
    })
}

/// The main header before its retained segments are parsed, which needs CAP.
struct RawMainHeader {
    siz: SizMarker,
    kind: CodestreamKind,
    capability: Option<CapabilityMarker>,
    segments: Vec<RawSegment>,
    /// Whether PPM packs the packet headers.
    packed_headers: bool,
    /// Where the first SOT marker is.
    end: u64,
}

fn read_main_header(
    reader: &mut HeaderReader<'_>,
    uses: &mut Vec<Part2Use>,
) -> Result<RawMainHeader> {
    const REPEATED: &str = "CAP, PRF and CPF are confined to one declaration in the main header";

    if reader.code(0)? != Marker::Soc {
        return Err(invalid(
            Some(0),
            None,
            "codestream must start with SOC marker",
        ));
    }
    let first = reader.segment(2)?;
    if first.marker != Marker::Siz {
        return Err(invalid(
            Some(first.offset),
            Some(first.marker),
            "SIZ must occur exactly once immediately after SOC",
        ));
    }
    let siz = parse_siz(&first.payload, first.offset)?;
    validate_siz(&siz)?;
    if siz.capabilities & RESERVED_RSIZ_BITS != 0 {
        note_use(
            uses,
            Part2Extension::ReservedCapability,
            Marker::Siz,
            first.offset,
        )?;
    }
    if siz.capabilities & 0x0101 == 0x0101 {
        return Err(invalid(
            Some(first.offset),
            Some(Marker::Siz),
            "Rsiz declares both a variable DC offset and a multiple component transformation",
        ));
    }

    let mut segments = Vec::new();
    let mut offset = first.next;
    let mut markers = filled(1, main_marker(&first))?;
    let mut capability = None;
    let mut profile = None;
    let mut corresponding = None;
    while reader.code(offset)? != Marker::Sot {
        let raw = reader.segment(offset)?;
        offset = raw.next;
        if !raw.marker.has_segment() {
            if raw.marker.is_reserved_parameterless() {
                continue;
            }
            return Err(invalid(
                Some(raw.offset),
                Some(raw.marker),
                "main header ended before SOT",
            ));
        }
        markers.try_append_one(main_marker(&raw))?;
        match raw.marker {
            Marker::Cap => set_once(
                &mut capability,
                parse_cap(&raw.payload, raw.offset)?,
                raw.offset,
                Marker::Cap,
                REPEATED,
            )?,
            Marker::Prf => set_once(
                &mut profile,
                parse_profile_words(&raw.payload, raw.offset, Marker::Prf)?,
                raw.offset,
                Marker::Prf,
                REPEATED,
            )?,
            Marker::Cpf => set_once(
                &mut corresponding,
                parse_corresponding_profile(&raw.payload, raw.offset)?,
                raw.offset,
                Marker::Cpf,
                REPEATED,
            )?,
            _ if segments::placement(raw.marker).is_some() => segments.try_append_one(raw)?,
            _ => {}
        }
    }
    let kind = validate_main_header_signalling(
        &siz,
        capability.as_ref(),
        profile.as_ref(),
        corresponding.as_ref(),
        &markers,
    )?;
    Ok(RawMainHeader {
        siz,
        kind,
        capability,
        segments,
        packed_headers: markers.iter().any(|segment| segment.marker == Marker::Ppm),
        end: offset,
    })
}

/// Ccap^2, or zero when CAP does not hold it.
fn part2_capability(capability: Option<&CapabilityMarker>) -> Result<u16> {
    let value = capability
        .and_then(|cap| cap.parameters.iter().find(|item| item.index == 2))
        .map_or(0, |item| item.value);
    if value & !(CCAP2_BLOCK_CODER | CCAP2_PRCL) != 0 {
        return Err(invalid(
            None,
            Some(Marker::Cap),
            "Ccap^2 sets bits that ISO/IEC 15444-2 reserves",
        ));
    }
    Ok(value)
}

/// Walk the tile-parts from `offset`, skipping their packet data, and return
/// the headers that hold a retained segment.
fn walk_tile_parts(
    reader: &mut HeaderReader<'_>,
    mut offset: u64,
    context: &segments::Context<'_>,
    main: &Part2Header,
    packed_main: bool,
    uses: &mut Vec<Part2Use>,
) -> Result<Vec<Part2Header>> {
    let extended_sot = context.rsiz & 0x0800 != 0;
    let main_progressions = Progressions::of(main)?;
    let tile_count =
        u64::from(context.siz.tile_count_x()?) * u64::from(context.siz.tile_count_y()?);
    let mut tiles = HeaderMap::<u16, TileState>::default();
    let mut tile_parts = Vec::new();
    let mut parts = 0_usize;
    while offset != reader.len {
        match reader.code(offset)? {
            Marker::Sot => {}
            Marker::Eoc => break,
            marker => {
                return Err(invalid(
                    Some(position(offset)?),
                    Some(marker),
                    "a tile-part must be followed by SOT or EOC",
                ));
            }
        }
        let start = offset;
        let start_marker = reader.segment(offset)?;
        parts += 1;
        if let Some(limits) = reader.limits {
            limits.check(0, 0, parts)?;
        }
        let sot_error = |message| {
            Err(invalid(
                Some(start_marker.offset),
                Some(Marker::Sot),
                message,
            ))
        };
        let sot =
            segments::start_of_tile_part(&start_marker.payload, start_marker.offset, extended_sot)?;
        if extended_sot {
            note_use(
                uses,
                Part2Extension::PrecinctDependentQuantisation,
                Marker::Sot,
                start_marker.offset,
            )?;
        }
        if u64::from(sot.tile_index) >= tile_count {
            return sot_error("SOT tile index is outside the SIZ tile grid");
        }
        let tile = tiles.get_or_default(sot.tile_index)?;
        if u32::from(sot.part) != tile.observed {
            return sot_error("SOT tile parts require dense TPsot values per tile");
        }
        tile.observed += 1;
        if let Some(total) = sot.total {
            if tile.observed > u32::from(total) {
                return sot_error("SOT TPsot is not below TNsot");
            }
            if *tile.total.get_or_insert(total) != total {
                return sot_error("SOT TNsot must be consistent for every tile part");
            }
        }

        offset = start_marker.next;
        let mut packed = packed_main;
        let mut builder = HeaderBuilder::new(context, uses, Some((sot.tile_index, sot.part)));
        loop {
            let raw = reader.segment(offset)?;
            offset = raw.next;
            match raw.marker {
                Marker::Sod => break,
                Marker::Siz
                | Marker::Cap
                | Marker::Prf
                | Marker::Cpf
                | Marker::Sot
                | Marker::Soc
                | Marker::Eoc
                | Marker::Eph => {
                    return Err(invalid(
                        Some(raw.offset),
                        Some(raw.marker),
                        "the marker is not allowed in a tile-part header",
                    ));
                }
                Marker::Ppt => packed = true,
                _ => {}
            }
            builder.push(&raw)?;
        }
        let header = builder.finish()?;
        check_precinct_lengths(&header, tile, packed, &main_progressions)?;
        if !header.segments.is_empty() {
            tile_parts.try_append_one(header)?;
        }

        // Without a length, the tile-part runs to EOC and is the last one.
        let Some(length) = sot.length else {
            break;
        };
        let end = start + u64::from(length);
        if end < offset {
            return sot_error("SOT Psot ends inside the tile-part header");
        }
        if end > reader.len {
            return Err(CodestreamError::TruncatedInput {
                offset: position(offset)?,
                needed: position(end - offset)?,
                remaining: position(reader.len - offset)?,
            });
        }
        offset = end;
    }
    Ok(tile_parts)
}

/// Check the conditions of A.3.14 on each tile-part header of a tile with RLT.
fn check_precinct_lengths(
    header: &Part2Header,
    tile: &mut TileState,
    packed_headers: bool,
    main: &Progressions,
) -> Result<()> {
    let own = Progressions::of(header)?;
    tile.progressions.changes = own.changes.or(tile.progressions.changes.take());
    tile.progressions.default = own.default.or(tile.progressions.default);
    let here = header
        .segments
        .iter()
        .find(|segment| segment.marker == segments::RLT)
        .map(|segment| segment.offset);
    if let Some(offset) = here
        && header.tile_part_index > 0
        && tile.precinct_lengths.is_none()
    {
        return Err(invalid(
            Some(offset),
            Some(segments::RLT),
            "the first tile-part header of a tile with RLT marker segments must hold one",
        ));
    }
    let Some(offset) = here.or(tile.precinct_lengths) else {
        return Ok(());
    };
    let message =
        if packed_headers {
            "RLT marker segments exclude packed packet headers"
        } else if tile.progressions.effective(main).iter().any(|progression| {
            matches!(progression, Part2Progression::Lrcp | Part2Progression::Rlcp)
        }) {
            "RLT marker segments need a progression that keeps a precinct's packets together"
        } else {
            tile.precinct_lengths = Some(offset);
            return Ok(());
        };
    Err(invalid(Some(offset), Some(segments::RLT), message))
}

fn main_marker(raw: &RawSegment) -> MarkerSegment {
    MarkerSegment {
        marker: raw.marker,
        offset: raw.offset,
        data_offset: raw.offset + 4,
        data_len: raw.payload.len(),
    }
}

/// The progressions that headers set.
#[derive(Default)]
struct Progressions {
    /// Those of POC.
    changes: Option<Vec<Part2Progression>>,
    /// That of COD.
    default: Option<Part2Progression>,
}

impl Progressions {
    fn of(header: &Part2Header) -> Result<Self> {
        let mut progressions = Self::default();
        for segment in &header.segments {
            match &segment.content {
                Part2SegmentContent::CodingStyle(style) if style.component.is_none() => {
                    progressions.default = style.progression;
                }
                Part2SegmentContent::ProgressionChanges(entries) => {
                    let changes = progressions.changes.get_or_insert_default();
                    changes
                        .try_reserve(entries.len())
                        .map_err(|_| CodestreamError::allocation_failed())?;
                    changes.extend(entries.iter().map(|entry| entry.progression));
                }
                _ => {}
            }
        }
        Ok(progressions)
    }

    /// The progressions in force for a tile that sets `self`. Any POC takes
    /// precedence over any COD (ISO/IEC 15444-1 A.6.6).
    fn effective<'a>(&'a self, main: &'a Self) -> &'a [Part2Progression] {
        self.changes
            .as_deref()
            .or(main.changes.as_deref())
            .or(self.default.as_ref().map(core::slice::from_ref))
            .or(main.default.as_ref().map(core::slice::from_ref))
            .unwrap_or(&[])
    }
}

/// Check that every index a marker segment refers to is defined in a header
/// that applies to it. A reference in the main header may be satisfied by any
/// header, since a tile can define what only it uses.
fn check_references(siz: &SizMarker, main: &Part2Header, tile_parts: &[Part2Header]) -> Result<()> {
    let mut defined = Definitions::default();
    defined.extend(main)?;
    let mut anywhere = Definitions::default();
    anywhere.extend(main)?;
    for header in tile_parts {
        anywhere.extend(header)?;
    }
    let depths = main
        .segments
        .iter()
        .find_map(|segment| match &segment.content {
            Part2SegmentContent::ComponentBitDepths(depths) => Some(depths.len()),
            _ => None,
        });
    let check = |header: &Part2Header, definitions: [&Definitions; 2]| {
        let scope = segments::ReferenceScope {
            definitions,
            codestream_components: usize::from(siz.component_count()),
            reconstructed_components: depths,
        };
        header
            .segments
            .iter()
            .try_for_each(|segment| segments::check_references(segment, header, &scope))
    };
    check(main, [&anywhere, &anywhere])?;
    for header in tile_parts {
        let mut own = Definitions::default();
        own.extend(header)?;
        check(header, [&own, &defined])?;
    }
    Ok(())
}
