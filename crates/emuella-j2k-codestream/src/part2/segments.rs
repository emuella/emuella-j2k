//! The marker segments of ISO/IEC 15444-2:2023 Annex A, one at a time.
//!
//! Each parser reads a segment whose length is already known, so everything
//! it allocates is a small multiple of the input it has read. The one
//! exception, a CBD segment that gives one depth for all components, is
//! bounded by the 16384 components that Table A.30 allows.

use crate::{HeaderItems, HeaderList, HeaderMap, append_header_bytes, filled, header_vec};
use alloc::collections::VecDeque;
use alloc::vec::Vec;

use super::super::{
    CodestreamError, Marker, Result, SizMarker, UnsupportedConstruct, invalid, unsupported,
};
use super::{
    ARBITRARY_KERNEL_RSIZ_BIT, CCAP2_BLOCK_CODER, CCAP2_PRCL, Definitions, Part2Extension,
    Part2Header, Part2Segment, SYMMETRIC_KERNEL_RSIZ_BIT, array_key,
};

pub(super) const DCO: Marker = Marker::Unknown(0xff70);
pub(crate) const VMS: Marker = Marker::Unknown(0xff71);
pub(super) const DFS: Marker = Marker::Unknown(0xff72);
pub(super) const ADS: Marker = Marker::Unknown(0xff73);
pub(super) const MCT: Marker = Marker::Unknown(0xff74);
pub(super) const MCC: Marker = Marker::Unknown(0xff75);
pub(super) const NLT: Marker = Marker::Unknown(0xff76);
pub(super) const MCO: Marker = Marker::Unknown(0xff77);
pub(super) const CBD: Marker = Marker::Unknown(0xff78);
pub(super) const ATK: Marker = Marker::Unknown(0xff79);
pub(super) const QPD: Marker = Marker::Unknown(0xff5a);
pub(super) const QPC: Marker = Marker::Unknown(0xff5b);
pub(crate) const RLT: Marker = Marker::Unknown(0xff95);

const SHORT: &str = "the marker segment is shorter than its fields";
const LONG: &str = "the marker segment is longer than its fields";
const RESERVED: &str = "the marker segment uses a value that ISO/IEC 15444-2 reserves";
const COMPONENT_RANGE: &str = "a component index is outside the components it refers to";

/// The headers that may hold a marker segment (Table A.19), and the Rsiz bits
/// of which one must be set.
pub(super) struct Placement {
    pub(super) main: bool,
    pub(super) first_tile_part: bool,
    pub(super) any_tile_part: bool,
    pub(super) capability: u16,
}

/// The placement of a marker segment that the walk retains, or `None` for one
/// that it skips.
pub(super) fn placement(marker: Marker) -> Option<Placement> {
    let (main, first_tile_part, any_tile_part, capability) = match marker {
        Marker::Cod | Marker::Coc | Marker::Qcd | Marker::Qcc | Marker::Rgn => {
            (true, true, false, 0)
        }
        Marker::Poc => (true, true, true, 0),
        DCO => (true, true, false, 0x0001),
        VMS => (true, true, false, 0x0008),
        DFS => (true, false, false, 0x0020),
        ADS => (true, true, false, 0x0020),
        ATK => (true, true, false, 0x0040 | 0x0080),
        CBD => (true, false, false, 0x0100),
        MCT | MCC | MCO => (true, true, false, 0x0100),
        NLT => (true, true, false, 0x0200),
        QPD | QPC => (true, true, true, 0x0800),
        RLT => (false, true, true, 0),
        _ => return None,
    };
    Some(Placement {
        main,
        first_tile_part,
        any_tile_part,
        capability,
    })
}

/// The typed content of a retained marker segment. A series of MCT or MCC
/// marker segments is one content, at the offset of its last member.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Part2SegmentContent {
    /// COD, or COC when `component` is set.
    CodingStyle(Part2CodingStyle),
    /// POC.
    ProgressionChanges(Vec<Part2ProgressionChange>),
    /// QCD, or QCC when `component` is set.
    Quantisation {
        component: Option<u16>,
        values: Part2Quantisation,
    },
    /// RGN.
    RegionOfInterest(Part2RegionOfInterest),
    /// DCO: one offset for each codestream component.
    DcOffsets(Part2Elements),
    /// VMS.
    VisualMasking(Part2VisualMasking),
    /// DFS: two-bit elements, unpacked.
    DownsamplingStyle { index: u8, sub_levels: Vec<u8> },
    /// ADS: two-bit elements, unpacked.
    DecompositionStyle {
        index: u8,
        sub_levels: Vec<u8>,
        structure: Vec<u8>,
    },
    /// ATK.
    Kernel(Part2Kernel),
    /// CBD: one depth for each reconstructed image component.
    ComponentBitDepths(Vec<Part2ComponentDepth>),
    /// MCT.
    TransformArray {
        index: u8,
        kind: Part2ArrayKind,
        elements: Part2Elements,
    },
    /// MCC.
    ComponentCollections {
        index: u8,
        collections: Vec<Part2McCollection>,
    },
    /// MCO: MCC indices in the order of the inverse transform.
    ComponentTransformOrder(Vec<u8>),
    /// NLT; `component` is `None` for all components.
    NonLinearity {
        component: Option<u16>,
        depth: Part2ComponentDepth,
        transform: Part2NonLinearity,
    },
    /// QPD, or QPC when `component` is set.
    PrecinctQuantisation(Part2PrecinctQuantisation),
    /// RLT.
    PrecinctLengths(Part2PrecinctLengths),
}

/// A progression order (Table A.7bis).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part2Progression {
    Lrcp,
    Rlcp,
    Rpcl,
    Pcrl,
    Cprl,
    /// Position-resolution level-component-layer.
    Prcl,
}

/// The multiple component transformation that COD selects (Table A.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part2ComponentTransform {
    None,
    /// The Part 1 RCT or ICT.
    Part1,
    Array,
    Wavelet,
    ArrayAndWavelet,
}

/// The decomposition that COD or COC selects (Table A.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part2Decomposition {
    /// This many dyadic levels.
    Dyadic(u8),
    /// The DFS (main header) or ADS (tile-part header) with this index.
    Style(u8),
}

/// A wavelet kernel (Tables A.10 and A.39).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part2WaveletReference {
    Irreversible97,
    Reversible53,
    /// The ATK marker segment with this index.
    Kernel(u8),
}

/// COD or COC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part2CodingStyle {
    pub component: Option<u16>,
    /// Scod or Scoc.
    pub style: u8,
    /// `None` in COC, as are the two fields that follow.
    pub progression: Option<Part2Progression>,
    pub layers: Option<u16>,
    pub component_transform: Option<Part2ComponentTransform>,
    pub decomposition: Part2Decomposition,
    /// The code-block width and height exponents.
    pub code_block: (u8, u8),
    pub code_block_style: u8,
    pub wavelet: Part2WaveletReference,
    /// The SSO field, present when Rsiz declares single sample overlap.
    pub single_sample_overlap: Option<u16>,
    /// Packed precinct exponents, from the lowest resolution level.
    pub precincts: Vec<u8>,
    /// The low bits of SXcod, which move the start of the arithmetic coding
    /// bypass: 0 leaves it at the fifth significant bit-plane, and 1, 2 and 3
    /// put it at the second, third and fourth.
    pub bypass_delay: Option<u8>,
}

/// One entry of POC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part2ProgressionChange {
    /// First resolution level and the one after the last.
    pub resolutions: (u8, u8),
    /// First component and the one after the last.
    pub components: (u16, u16),
    pub layer_end: u16,
    pub progression: Part2Progression,
}

/// A quantisation style (Table A.12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part2QuantisationStyle {
    None,
    ScalarDerived,
    ScalarExpounded,
    /// One deadzone and one step size.
    DeadzoneAndStepDerived,
    /// One deadzone for all sub-bands and a step size for each.
    DeadzoneDerived,
    /// A deadzone and a step size for each sub-band.
    DeadzoneExpounded,
    TrellisDerived,
    TrellisExpounded,
}

/// The values of Sqcd, Sqcc, Sqpd or Sqpc and of the field that follows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part2Quantisation {
    pub style: Part2QuantisationStyle,
    pub guard_bits: u8,
    /// `num_nz` values (Table A.13 or A.14).
    pub deadzones: Vec<i16>,
    /// Packed exponents and mantissas; without quantisation, the 8-bit value.
    pub steps: Vec<u16>,
}

/// RGN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part2RegionOfInterest {
    /// `None` for all components.
    pub component: Option<u16>,
    /// Whether Crgn has the 16 bits of Table A.17 where Part 1 has eight.
    pub wide_selector: bool,
    pub shift: u8,
    pub shape: Part2RegionShape,
}

/// The region that RGN describes (Table A.16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part2RegionShape {
    /// The Part 1 maximum shift method.
    MaximumShift,
    /// Two corners, each a horizontal and a vertical coordinate.
    Rectangle([u32; 4]),
    /// The centre and the half axes.
    Ellipse([u32; 4]),
}

/// An array of signalled numbers.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Part2Elements {
    U8(Vec<u8>),
    I8(Vec<i8>),
    I16(Vec<i16>),
    I32(Vec<i32>),
    F32(Vec<f32>),
    F64(Vec<f64>),
    /// Big-endian 128-bit floating point.
    F128(Vec<[u8; 16]>),
}

/// The number formats that Annex A gives arrays.
#[derive(Debug, Clone, Copy)]
enum ElementType {
    U8,
    I8,
    I16,
    I32,
    F32,
    F64,
    F128,
}

/// VMS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part2VisualMasking {
    /// `None` for all components.
    pub component: Option<u16>,
    pub minimum_level: u8,
    pub respect_block_boundaries: bool,
    pub window_width: u8,
    pub bits_retained: u8,
    /// 128 times the exponent alpha.
    pub alpha: u8,
    /// 128 times the exponent beta.
    pub beta: u8,
}

/// ATK.
#[derive(Debug, Clone, PartialEq)]
pub struct Part2Kernel {
    pub index: u8,
    pub reversible: bool,
    /// Whether the filters are whole-sample symmetric.
    pub whole_sample_symmetric: bool,
    /// Whether lifting extends the signal whole-sample symmetrically, rather
    /// than by its boundary sample.
    pub symmetric_extension: bool,
    /// Whether the first reconstruction step modifies the odd subsequence.
    pub starts_odd: bool,
    /// Katk, for an irreversible kernel.
    pub scale: Option<Part2Elements>,
    pub steps: Vec<Part2AtkStep>,
    /// Batk, one for each step of a reversible kernel.
    pub residues: Part2Elements,
    /// Aatk of all steps, in order.
    pub coefficients: Part2Elements,
}

/// One lifting step of ATK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part2AtkStep {
    /// Oatk; zero when the segment holds none.
    pub offset: i8,
    /// Eatk; zero when the segment holds none.
    pub exponent: u8,
    /// How many of the kernel's coefficients belong to this step.
    pub coefficients: u8,
}

/// A bit depth and signedness (Tables A.31 and A.43).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part2ComponentDepth {
    pub bits_per_sample: u8,
    pub signed: bool,
}

/// The type of an MCT array (Table A.33).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part2ArrayKind {
    Dependency = 0,
    Decorrelation = 1,
    Offset = 2,
}

/// One component collection of MCC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part2McCollection {
    pub inputs: Vec<u16>,
    pub outputs: Vec<u16>,
    pub operator: Part2McOperator,
    /// The MCT offset array, or `None` for no offsets.
    pub offsets: Option<u8>,
}

/// The transform of one component collection (Tables A.35, A.38 and A.39).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part2McOperator {
    Dependency {
        array: Option<u8>,
        reversible: bool,
    },
    Decorrelation {
        array: Option<u8>,
        reversible: bool,
    },
    Wavelet {
        wavelet: Part2WaveletReference,
        levels: u8,
        /// Omcc.
        origin: u32,
    },
}

/// The non-linear point transformation of NLT (Table A.44).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part2NonLinearity {
    None,
    /// E, S, T, A and B, each an 8-bit integer above a 16-bit fraction.
    Gamma([u32; 5]),
    LookUpTable {
        minimum: u32,
        maximum: u32,
        /// PTval.
        precision: u8,
        values: Vec<u32>,
    },
    /// Conversion between binary complement and sign-magnitude.
    SignMagnitude,
}

/// QPD or QPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part2PrecinctQuantisation {
    pub component: Option<u16>,
    pub resolution_level: u8,
    pub precinct: u16,
    pub values: Part2Quantisation,
}

/// RLT (Table A.51).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part2PrecinctLengths {
    /// A description of the RLT marker segments that follow.
    Index {
        total_bytes: u32,
        descriptors: Vec<u16>,
    },
    Lengths(Vec<u32>),
}

/// What the parse of a segment needs to know of the codestream.
pub(super) struct Context<'a> {
    pub(super) rsiz: u16,
    pub(super) ccap2: u16,
    pub(super) siz: &'a SizMarker,
}

impl Context<'_> {
    fn declares(&self, bits: u16) -> bool {
        self.rsiz & bits != 0
    }

    fn component_count(&self) -> u16 {
        self.siz.component_count()
    }
}

/// A cursor over a segment's payload whose errors name the segment.
pub(super) struct Fields<'a> {
    marker: Marker,
    offset: usize,
    bytes: &'a [u8],
}

impl<'a> Fields<'a> {
    pub(super) fn new(marker: Marker, offset: usize, bytes: &'a [u8]) -> Self {
        Self {
            marker,
            offset,
            bytes,
        }
    }

    fn invalid(&self, message: &'static str) -> CodestreamError {
        invalid(Some(self.offset), Some(self.marker), message)
    }

    fn refuse(&self, extension: Part2Extension) -> CodestreamError {
        unsupported(
            Some(self.offset),
            Some(self.marker),
            UnsupportedConstruct::Part2Capabilities,
            extension.refusal(),
        )
    }

    fn require(&self, valid: bool, message: &'static str) -> Result<()> {
        if valid {
            Ok(())
        } else {
            Err(self.invalid(message))
        }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self
            .bytes
            .split_at_checked(len)
            .ok_or_else(|| self.invalid(SHORT))?;
        self.bytes = rest;
        Ok(taken)
    }

    fn array<const LEN: usize>(&mut self) -> Result<[u8; LEN]> {
        let mut bytes = [0; LEN];
        bytes.copy_from_slice(self.take(LEN)?);
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8> {
        self.array::<1>().map(|[byte]| byte)
    }

    fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_be_bytes)
    }

    fn u24(&mut self) -> Result<u32> {
        self.array::<3>()
            .map(|[high, middle, low]| u32::from_be_bytes([0, high, middle, low]))
    }

    fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_be_bytes)
    }

    fn rest(&mut self) -> &'a [u8] {
        core::mem::take(&mut self.bytes)
    }

    fn finish(&self) -> Result<()> {
        self.require(self.bytes.is_empty(), LONG)
    }

    /// A component index of 8 or 16 bits, by the number of components.
    fn component(&mut self, context: &Context<'_>) -> Result<u16> {
        let component = if context.component_count() < 257 {
            u16::from(self.u8()?)
        } else {
            self.u16()?
        };
        self.require(component < context.component_count(), COMPONENT_RANGE)?;
        Ok(component)
    }

    /// A 16-bit component index, or 65535 for all components.
    fn component_or_all(&mut self) -> Result<Option<u16>> {
        match self.u16()? {
            u16::MAX => Ok(None),
            component @ 0..=16383 => Ok(Some(component)),
            _ => Err(self.invalid(RESERVED)),
        }
    }

    fn elements(&mut self, kind: ElementType, count: usize) -> Result<Part2Elements> {
        let bytes = self.take(
            count
                .checked_mul(kind.size())
                .ok_or(CodestreamError::SizeOverflow)?,
        )?;
        kind.read(bytes)
    }

    fn depth(&mut self) -> Result<Part2ComponentDepth> {
        let value = self.u8()?;
        self.require(value & 0x7f <= 37, RESERVED)?;
        Ok(Part2ComponentDepth {
            bits_per_sample: (value & 0x7f) + 1,
            signed: value & 0x80 != 0,
        })
    }

    fn progression(&mut self, context: &Context<'_>) -> Result<Part2Progression> {
        Ok(match self.u8()? {
            0 => Part2Progression::Lrcp,
            1 => Part2Progression::Rlcp,
            2 => Part2Progression::Rpcl,
            3 => Part2Progression::Pcrl,
            4 => Part2Progression::Cprl,
            5 if context.ccap2 & CCAP2_PRCL != 0 => Part2Progression::Prcl,
            _ => return Err(self.invalid("the marker segment sets a reserved progression order")),
        })
    }

    /// `count` indices of 8 or 16 bits.
    fn indices(&mut self, count: usize, wide: bool) -> Result<Vec<u16>> {
        let bytes = self.take(if wide { count * 2 } else { count })?;
        let indices: Vec<u16> = if wide {
            big_endian(bytes, u16::from_be_bytes)?
        } else {
            bytes.iter().copied().map(u16::from).collect_header()?
        };
        self.require(indices.iter().all(|index| *index <= 16383), RESERVED)?;
        Ok(indices)
    }

    /// Nmcc or Mmcc, and the indices that follow it.
    fn counted_indices(&mut self) -> Result<Vec<u16>> {
        let field = self.u16()?;
        let count = field & 0x7fff;
        self.require((1..=16384).contains(&count), RESERVED)?;
        self.indices(usize::from(count), field & 0x8000 != 0)
    }
}

fn big_endian<const LEN: usize, T>(bytes: &[u8], read: impl Fn([u8; LEN]) -> T) -> Result<Vec<T>> {
    bytes
        .as_chunks::<LEN>()
        .0
        .iter()
        .map(|chunk| read(*chunk))
        .collect_header()
}

impl ElementType {
    fn size(self) -> usize {
        match self {
            Self::U8 | Self::I8 => 1,
            Self::I16 => 2,
            Self::I32 | Self::F32 => 4,
            Self::F64 => 8,
            Self::F128 => 16,
        }
    }

    /// The whole elements that `bytes` holds.
    fn read(self, bytes: &[u8]) -> Result<Part2Elements> {
        Ok(match self {
            Self::U8 => Part2Elements::U8(bytes.iter().copied().collect_header()?),
            Self::I8 => Part2Elements::I8(big_endian(bytes, i8::from_be_bytes)?),
            Self::I16 => Part2Elements::I16(big_endian(bytes, i16::from_be_bytes)?),
            Self::I32 => Part2Elements::I32(big_endian(bytes, i32::from_be_bytes)?),
            Self::F32 => Part2Elements::F32(big_endian(bytes, f32::from_be_bytes)?),
            Self::F64 => Part2Elements::F64(big_endian(bytes, f64::from_be_bytes)?),
            Self::F128 => Part2Elements::F128(big_endian(bytes, |chunk| chunk)?),
        })
    }
}

impl Part2Elements {
    /// The number of elements.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::U8(values) => values.len(),
            Self::I8(values) => values.len(),
            Self::I16(values) => values.len(),
            Self::I32(values) => values.len(),
            Self::F32(values) => values.len(),
            Self::F64(values) => values.len(),
            Self::F128(values) => values.len(),
        }
    }

    /// Whether there are no elements.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Parse any retained segment other than MCT, MCC and RLT, whose content
/// depends on earlier segments of the same header.
pub(super) fn parse(fields: &mut Fields<'_>, context: &Context<'_>) -> Result<Part2SegmentContent> {
    let content = match fields.marker {
        Marker::Cod => Part2SegmentContent::CodingStyle(coding_style(fields, context, false)?),
        Marker::Coc => Part2SegmentContent::CodingStyle(coding_style(fields, context, true)?),
        Marker::Poc => progression_changes(fields, context)?,
        Marker::Qcd => Part2SegmentContent::Quantisation {
            component: None,
            values: quantisation(fields, context)?,
        },
        Marker::Qcc => Part2SegmentContent::Quantisation {
            component: Some(fields.component(context)?),
            values: quantisation(fields, context)?,
        },
        Marker::Rgn => region_of_interest(fields, context)?,
        DCO => dc_offsets(fields, context)?,
        VMS => visual_masking(fields)?,
        DFS => downsampling_style(fields)?,
        ADS => decomposition_style(fields)?,
        ATK => kernel(fields, context)?,
        CBD => component_bit_depths(fields)?,
        MCO => {
            let count = usize::from(fields.u8()?);
            Part2SegmentContent::ComponentTransformOrder(
                fields.take(count)?.iter().copied().collect_header()?,
            )
        }
        NLT => non_linearity(fields)?,
        QPD | QPC => precinct_quantisation(fields, context)?,
        _ => return Err(fields.invalid("the marker segment is not one of ISO/IEC 15444-2")),
    };
    fields.finish()?;
    Ok(content)
}

fn coding_style(
    fields: &mut Fields<'_>,
    context: &Context<'_>,
    for_component: bool,
) -> Result<Part2CodingStyle> {
    let component = for_component
        .then(|| fields.component(context))
        .transpose()?;
    let style = fields.u8()?;
    let mut progression = None;
    let mut layers = None;
    let mut component_transform = None;
    if for_component {
        // Tables A.11bis and A.49 mention COC, but no COC field holds SXcod.
        if style & !0x01 == 0x20 && context.ccap2 & CCAP2_BLOCK_CODER != 0 {
            return Err(fields.refuse(Part2Extension::BlockCoderExtensions));
        }
        fields.require(
            style & !0x01 == 0,
            "COC sets coding-style bits that only COD defines",
        )?;
    } else {
        fields.require(
            style & 0xc0 == 0,
            "COD sets coding-style bits that ISO/IEC 15444-2 reserves",
        )?;
        fields.require(
            style & 0x20 == 0 || context.ccap2 & CCAP2_BLOCK_CODER != 0,
            "COD sets the block coder extension bit without its Ccap^2 capability",
        )?;
        progression = Some(fields.progression(context)?);
        let count = fields.u16()?;
        fields.require(count != 0, "COD must declare at least one quality layer")?;
        layers = Some(count);
        component_transform = Some(match fields.u8()? {
            0 => Part2ComponentTransform::None,
            1 => Part2ComponentTransform::Part1,
            2 if context.declares(0x0100) => Part2ComponentTransform::Array,
            4 if context.declares(0x0100) => Part2ComponentTransform::Wavelet,
            6 if context.declares(0x0100) => Part2ComponentTransform::ArrayAndWavelet,
            _ => {
                return Err(
                    fields.invalid("COD multiple-component transform field uses a reserved value")
                );
            }
        });
    }
    let decomposition = match fields.u8()? {
        levels @ 0..=32 => Part2Decomposition::Dyadic(levels),
        index @ 0x81.. if context.declares(0x0020) => Part2Decomposition::Style(index & 0x7f),
        _ => return Err(fields.invalid("the decomposition field uses a reserved value")),
    };
    let [width, height, code_block_style, wavelet] = fields.array()?;
    fields.require(
        width <= 8 && height <= 8 && width + height <= 8,
        "code-block exponents are outside the Part 1 bounds",
    )?;
    let wavelet = wavelet_reference(wavelet);
    fields.require(
        !matches!(wavelet, Part2WaveletReference::Kernel(_)) || context.declares(0x0040 | 0x0080),
        "the transformation field uses a reserved value",
    )?;

    // Tables A.7 and A.11 give the SSO field 16 bits where the text of A.2.3
    // gives it eight. A segment that fits only the second reading is refused.
    let precinct_count = (style & 0x01 != 0).then_some(match decomposition {
        Part2Decomposition::Dyadic(levels) => Some(usize::from(levels) + 1),
        Part2Decomposition::Style(_) => None,
    });
    let trailing = if style & 0x20 != 0 { 2 } else { 0 };
    let overlap = if context.declares(0x0010) { 2 } else { 0 };
    let precinct_count = match precinct_count {
        None => 0,
        Some(Some(count)) => count,
        // The number of levels is in the DFS or ADS marker segment.
        Some(None) => {
            let count = fields
                .bytes
                .len()
                .checked_sub(trailing + overlap)
                .ok_or_else(|| fields.invalid(SHORT))?;
            fields.require(
                (1..=33).contains(&count),
                "the number of precinct sizes is outside the possible decomposition levels",
            )?;
            count
        }
    };
    if overlap != 0 && fields.bytes.len() + 1 == overlap + precinct_count + trailing {
        return Err(fields.refuse(Part2Extension::SingleSampleOverlap));
    }
    let single_sample_overlap = (overlap != 0).then(|| fields.u16()).transpose()?;
    if let Some(overlap) = single_sample_overlap {
        fields.require(
            overlap & 0x0700 == 0 && (overlap & 0x0800 == 0 || overlap & 0x4000 != 0),
            "the single sample overlap field uses a reserved value",
        )?;
    }
    let precincts = fields
        .take(precinct_count)?
        .iter()
        .copied()
        .collect_header()?;
    fields.require(
        matches!(decomposition, Part2Decomposition::Style(_))
            || precincts
                .iter()
                .skip(1)
                .all(|packed| packed & 0x0f != 0 && packed >> 4 != 0),
        "precinct exponents may be zero only at the lowest resolution",
    )?;
    let bypass_delay = (trailing != 0)
        .then(|| {
            let extension = fields.u16()?;
            fields.require(extension & !0x0003 == 0, RESERVED)?;
            Ok::<_, CodestreamError>(extension as u8)
        })
        .transpose()?;
    Ok(Part2CodingStyle {
        component,
        style,
        progression,
        layers,
        component_transform,
        decomposition,
        code_block: (width + 2, height + 2),
        code_block_style,
        wavelet,
        single_sample_overlap,
        precincts,
        bypass_delay,
    })
}

fn wavelet_reference(value: u8) -> Part2WaveletReference {
    match value {
        0 => Part2WaveletReference::Irreversible97,
        1 => Part2WaveletReference::Reversible53,
        index => Part2WaveletReference::Kernel(index),
    }
}

fn progression_changes(
    fields: &mut Fields<'_>,
    context: &Context<'_>,
) -> Result<Part2SegmentContent> {
    let wide = context.component_count() >= 257;
    let mut changes = header_vec(fields.bytes.len() / if wide { 9 } else { 7 })?;
    fields.require(!fields.bytes.is_empty(), SHORT)?;
    while !fields.bytes.is_empty() {
        let first_level = fields.u8()?;
        let first_component = if wide {
            fields.u16()?
        } else {
            u16::from(fields.u8()?)
        };
        let layer_end = fields.u16()?;
        let level_end = fields.u8()?;
        // Zero stands for one more than the field can hold.
        let component_end = match (
            wide,
            if wide {
                fields.u16()?
            } else {
                u16::from(fields.u8()?)
            },
        ) {
            (false, 0) => 256,
            (true, 0) => 16384,
            (_, end) => end,
        };
        fields.require(
            first_level < level_end
                && level_end <= 33
                && first_component < component_end
                && component_end <= 16384
                && layer_end != 0,
            "POC declares an empty or out-of-range progression volume",
        )?;
        changes.push(Part2ProgressionChange {
            resolutions: (first_level, level_end),
            components: (first_component, component_end),
            layer_end,
            progression: fields.progression(context)?,
        });
    }
    Ok(Part2SegmentContent::ProgressionChanges(changes))
}

fn quantisation(fields: &mut Fields<'_>, context: &Context<'_>) -> Result<Part2Quantisation> {
    use Part2QuantisationStyle as Style;

    let field = fields.u8()?;
    let style = match field & 0x1f {
        0 => Style::None,
        1 => Style::ScalarDerived,
        2 => Style::ScalarExpounded,
        3 if context.declares(0x0002) => Style::DeadzoneAndStepDerived,
        4 if context.declares(0x0002) => Style::DeadzoneDerived,
        5 if context.declares(0x0002) => Style::DeadzoneExpounded,
        9 if context.declares(0x0004) => Style::TrellisDerived,
        10 if context.declares(0x0004) => Style::TrellisExpounded,
        _ => return Err(fields.invalid("the quantisation style uses a reserved value")),
    };
    let mut deadzones = Vec::new();
    if style == Style::DeadzoneDerived {
        deadzones.try_append_one(fields.u16()? as i16)?;
    }
    let bytes = fields.rest();
    let size = match style {
        Style::None => 1,
        Style::DeadzoneAndStepDerived | Style::DeadzoneExpounded => 4,
        _ => 2,
    };
    let derived = matches!(
        style,
        Style::ScalarDerived | Style::DeadzoneAndStepDerived | Style::TrellisDerived
    );
    fields.require(
        !bytes.is_empty() && bytes.len().is_multiple_of(size) && (!derived || bytes.len() == size),
        "the quantisation values do not match their style",
    )?;
    let steps = match size {
        1 => bytes.iter().copied().map(u16::from).collect_header()?,
        2 => big_endian(bytes, u16::from_be_bytes)?,
        _ => {
            deadzones = big_endian(bytes, |[high, low, _, _]: [u8; 4]| {
                i16::from_be_bytes([high, low])
            })?;
            big_endian(bytes, |[_, _, high, low]: [u8; 4]| {
                u16::from_be_bytes([high, low])
            })?
        }
    };
    Ok(Part2Quantisation {
        style,
        guard_bits: field >> 5,
        deadzones,
        steps,
    })
}

fn region_of_interest(
    fields: &mut Fields<'_>,
    context: &Context<'_>,
) -> Result<Part2SegmentContent> {
    // Table A.17 gives Crgn 16 bits whatever Csiz is; Part 1 gives it eight
    // for fewer than 257 components. The length tells the two apart, since a
    // maximum-shift segment then holds two more bytes and a shape 18.
    let narrow = context.component_count() < 257;
    let remaining = fields.bytes.len();
    let wide_selector = narrow && context.declares(0x0400) && matches!(remaining, 4 | 20);
    let component = if narrow && !wide_selector {
        Some(fields.component(context)?)
    } else {
        let component = fields.component_or_all()?;
        fields.require(
            component.is_some() || context.declares(0x0400),
            COMPONENT_RANGE,
        )?;
        component
    };
    let style = fields.u8()?;
    fields.require(
        style == 0 || context.declares(0x0400) && style <= 2,
        "the region-of-interest style uses a reserved value",
    )?;
    let shift = fields.u8()?;
    let mut corners =
        || -> Result<[u32; 4]> { Ok([fields.u32()?, fields.u32()?, fields.u32()?, fields.u32()?]) };
    let shape = match style {
        0 => Part2RegionShape::MaximumShift,
        1 => Part2RegionShape::Rectangle(corners()?),
        _ => Part2RegionShape::Ellipse(corners()?),
    };
    Ok(Part2SegmentContent::RegionOfInterest(
        Part2RegionOfInterest {
            component,
            wide_selector,
            shift,
            shape,
        },
    ))
}

fn dc_offsets(fields: &mut Fields<'_>, context: &Context<'_>) -> Result<Part2SegmentContent> {
    let kind = match fields.u8()? {
        0 => ElementType::U8,
        1 => ElementType::I16,
        2 => ElementType::F32,
        3 => ElementType::F64,
        _ => return Err(fields.invalid(RESERVED)),
    };
    let count = usize::from(context.component_count());
    Ok(Part2SegmentContent::DcOffsets(
        fields.elements(kind, count)?,
    ))
}

fn visual_masking(fields: &mut Fields<'_>) -> Result<Part2SegmentContent> {
    let component = fields.component_or_all()?;
    let [level, window_width, bits_retained, alpha, beta] = fields.array()?;
    fields.require(level & 0x7f <= 32 && window_width <= 8, RESERVED)?;
    Ok(Part2SegmentContent::VisualMasking(Part2VisualMasking {
        component,
        minimum_level: level & 0x7f,
        respect_block_boundaries: level & 0x80 != 0,
        window_width,
        bits_retained,
        alpha,
        beta,
    }))
}

/// `count` two-bit elements, the first in the most significant bits.
fn two_bit_string(fields: &mut Fields<'_>, count: u8) -> Result<Vec<u8>> {
    let bytes = fields.take(usize::from(count).div_ceil(4))?;
    bytes
        .iter()
        .flat_map(|byte| [byte >> 6, byte >> 4 & 3, byte >> 2 & 3, byte & 3])
        .take(usize::from(count))
        .collect_header()
}

fn downsampling_style(fields: &mut Fields<'_>) -> Result<Part2SegmentContent> {
    // A.3.3 gives Sdfs one byte by Equation A-2 and two by Table A.25.
    // Only consume a high zero when the segment fits the wide layout alone.
    if let [0, index, count, string @ ..] = fields.bytes
        && string.len() == usize::from(*count).div_ceil(4)
    {
        fields.require(*index <= 15, RESERVED)?;
        // The same bytes may fit compact index zero with `index` splits.
        // COD and COC cannot select zero, but an unused DFS need not be named.
        if *index == 0 || string.len() + 1 == usize::from(*index).div_ceil(4) {
            return Err(fields.refuse(Part2Extension::ArbitraryDecomposition));
        }
        fields.u8()?;
    }
    let index = fields.u8()?;
    fields.require((1..=127).contains(&index), RESERVED)?;
    let count = fields.u8()?;
    Ok(Part2SegmentContent::DownsamplingStyle {
        index,
        sub_levels: two_bit_string(fields, count)?,
    })
}

fn decomposition_style(fields: &mut Fields<'_>) -> Result<Part2SegmentContent> {
    let index = fields.u8()?;
    fields.require((1..=127).contains(&index), RESERVED)?;
    let count = fields.u8()?;
    let sub_levels = two_bit_string(fields, count)?;
    let structure_count = fields.u8()?;
    // Each string is padded to a byte. Equation A-3 instead rounds their sum
    // up, which can be one byte less.
    let summed = (usize::from(count) + usize::from(structure_count)).div_ceil(4);
    if sub_levels.len().div_ceil(4) + fields.bytes.len() == summed
        && fields.bytes.len() < usize::from(structure_count).div_ceil(4)
    {
        return Err(fields.refuse(Part2Extension::ArbitraryDecomposition));
    }
    Ok(Part2SegmentContent::DecompositionStyle {
        index,
        sub_levels,
        structure: two_bit_string(fields, structure_count)?,
    })
}

fn kernel(fields: &mut Fields<'_>, context: &Context<'_>) -> Result<Part2SegmentContent> {
    let field = fields.u16()?;
    let index = field as u8;
    let kind = match field >> 8 & 7 {
        0 => ElementType::I8,
        1 => ElementType::I16,
        2 => ElementType::F32,
        3 => ElementType::F64,
        4 => ElementType::F128,
        _ => return Err(fields.invalid(RESERVED)),
    };
    let whole_sample_symmetric = field & 0x0800 != 0;
    let reversible = field & 0x1000 != 0;
    let symmetric_extension = field & 0x4000 != 0;
    fields.require(
        index >= 2 && field & 0x8000 == 0 && (symmetric_extension || !whole_sample_symmetric),
        RESERVED,
    )?;
    let (capability, undeclared) = if whole_sample_symmetric {
        (
            SYMMETRIC_KERNEL_RSIZ_BIT,
            "ATK gives a whole-sample symmetric kernel, which Rsiz does not declare",
        )
    } else {
        (
            ARBITRARY_KERNEL_RSIZ_BIT,
            "ATK gives an arbitrary kernel, which Rsiz does not declare",
        )
    };
    fields.require(context.declares(capability), undeclared)?;
    let scale = (!reversible)
        .then(|| fields.elements(kind, 1))
        .transpose()?;
    let count = usize::from(fields.u8()?);
    let mut steps = header_vec(count)?;
    let mut residues = Vec::new();
    let mut coefficients = Vec::new();
    for _ in 0..count {
        let offset = if whole_sample_symmetric {
            0
        } else {
            fields.u8()? as i8
        };
        let mut exponent = 0;
        if reversible {
            exponent = fields.u8()?;
            append_header_bytes(&mut residues, fields.take(kind.size())?)?;
        }
        let step_coefficients = fields.u8()?;
        append_header_bytes(
            &mut coefficients,
            fields.take(usize::from(step_coefficients) * kind.size())?,
        )?;
        steps.push(Part2AtkStep {
            offset,
            exponent,
            coefficients: step_coefficients,
        });
    }
    Ok(Part2SegmentContent::Kernel(Part2Kernel {
        index,
        reversible,
        whole_sample_symmetric,
        symmetric_extension,
        starts_odd: field & 0x2000 != 0,
        scale,
        steps,
        residues: kind.read(&residues)?,
        coefficients: kind.read(&coefficients)?,
    }))
}

fn component_bit_depths(fields: &mut Fields<'_>) -> Result<Part2SegmentContent> {
    let field = fields.u16()?;
    let count = usize::from(field & 0x7fff);
    fields.require((1..=16384).contains(&count), RESERVED)?;
    let depths = if field & 0x8000 != 0 {
        filled(count, fields.depth()?)?
    } else {
        fields.require(
            fields.bytes.len() == count,
            "CBD holds another number of depths",
        )?;
        (0..count).map(|_| fields.depth()).try_collect_header()?
    };
    Ok(Part2SegmentContent::ComponentBitDepths(depths))
}

fn non_linearity(fields: &mut Fields<'_>) -> Result<Part2SegmentContent> {
    let component = fields.component_or_all()?;
    let depth = fields.depth()?;
    let transform = match fields.u8()? {
        0 => Part2NonLinearity::None,
        1 => {
            let mut parameters = [0; 5];
            for parameter in &mut parameters {
                *parameter = fields.u24()?;
            }
            let [exponent, slope, _, a, _] = parameters;
            fields.require(
                exponent != 0 && slope != 0 && a != 0,
                "NLT gamma parameters E, S and A must not be zero",
            )?;
            Part2NonLinearity::Gamma(parameters)
        }
        2 => {
            let last_point = fields.u16()?;
            let minimum = fields.u32()?;
            let maximum = fields.u32()?;
            let precision = fields.u8()?;
            fields.require(
                (1..=8191).contains(&last_point) && maximum != 0 && (1..=32).contains(&precision),
                RESERVED,
            )?;
            let count = usize::from(last_point) + 1;
            let values: Vec<u32> = match precision {
                ..=8 => fields
                    .take(count)?
                    .iter()
                    .copied()
                    .map(u32::from)
                    .collect_header()?,
                9..=16 => big_endian(fields.take(count * 2)?, |bytes| {
                    u32::from(u16::from_be_bytes(bytes))
                })?,
                _ => big_endian(fields.take(count * 4)?, u32::from_be_bytes)?,
            };
            fields.require(
                values
                    .iter()
                    .all(|value| u64::from(*value) < 1_u64 << precision),
                "an NLT table value exceeds its declared precision",
            )?;
            Part2NonLinearity::LookUpTable {
                minimum,
                maximum,
                precision,
                values,
            }
        }
        3 => Part2NonLinearity::SignMagnitude,
        _ => return Err(fields.invalid(RESERVED)),
    };
    Ok(Part2SegmentContent::NonLinearity {
        component,
        depth,
        transform,
    })
}

fn precinct_quantisation(
    fields: &mut Fields<'_>,
    context: &Context<'_>,
) -> Result<Part2SegmentContent> {
    let component = (fields.marker == QPC)
        .then(|| fields.component(context))
        .transpose()?;
    // Equations A-8 and A-10 leave the level one byte where Tables A.47 and
    // A.48 give it 16 bits.
    let level = fields.u8()?;
    fields.require(level & 0x7f <= 32, RESERVED)?;
    let precinct = if level & 0x80 != 0 {
        fields.u16()?
    } else {
        u16::from(fields.u8()?)
    };
    Ok(Part2SegmentContent::PrecinctQuantisation(
        Part2PrecinctQuantisation {
            component,
            resolution_level: level & 0x7f,
            precinct,
            values: quantisation(fields, context)?,
        },
    ))
}

/// The members seen so far of a series of MCT or MCC marker segments.
pub(super) struct Series {
    pub(super) offset: usize,
    /// Imct, which every member repeats; zero for MCC.
    field: u16,
    /// Ymct or Ymcc.
    last: u16,
    next: u32,
    /// Qmcc; zero for MCT.
    collections: u16,
    bytes: Vec<u8>,
}

impl Series {
    pub(super) fn complete(&self) -> bool {
        self.next > u32::from(self.last)
    }

    /// Append the rest of `fields`, whose Z field is `position`.
    fn append(&mut self, fields: &mut Fields<'_>, position: u16, field: u16) -> Result<()> {
        fields.require(
            !self.complete() && u32::from(position) == self.next && field == self.field,
            "a series of marker segments repeats or skips a member",
        )?;
        self.next += 1;
        self.offset = fields.offset;
        append_header_bytes(&mut self.bytes, fields.rest())?;
        Ok(())
    }
}

/// Add an MCT marker segment, and return the array that it completes.
pub(super) fn transform_array(
    fields: &mut Fields<'_>,
    series: &mut HeaderMap<u16, Series>,
) -> Result<Option<Part2SegmentContent>> {
    let position = fields.u16()?;
    let field = fields.u16()?;
    let index = field as u8;
    let kind = match field >> 8 & 3 {
        0 => Part2ArrayKind::Dependency,
        1 => Part2ArrayKind::Decorrelation,
        2 => Part2ArrayKind::Offset,
        _ => return Err(fields.invalid(RESERVED)),
    };
    let element = match field >> 10 & 3 {
        0 => ElementType::I16,
        1 => ElementType::I32,
        2 => ElementType::F32,
        _ => ElementType::F64,
    };
    fields.require(index != 0 && field & 0xf000 == 0, RESERVED)?;
    let last = (position == 0).then(|| fields.u16()).transpose()?;
    let array = member(fields, series, array_key(index, kind), last, field, 0)?;
    array.append(fields, position, field)?;
    if !array.complete() {
        return Ok(None);
    }
    let bytes = core::mem::take(&mut array.bytes);
    fields.require(
        !bytes.is_empty() && bytes.len().is_multiple_of(element.size()),
        "an MCT array does not hold a whole number of elements",
    )?;
    Ok(Some(Part2SegmentContent::TransformArray {
        index,
        kind,
        elements: element.read(&bytes)?,
    }))
}

/// The series that a segment belongs to, which `last` starts.
fn member<'a, Key: Ord + Copy>(
    fields: &Fields<'_>,
    series: &'a mut HeaderMap<Key, Series>,
    key: Key,
    last: Option<u16>,
    field: u16,
    collections: u16,
) -> Result<&'a mut Series> {
    if let Some(last) = last {
        let added = series.insert_once(
            key,
            Series {
                offset: fields.offset,
                field,
                last,
                next: 0,
                collections,
                bytes: Vec::new(),
            },
        )?;
        fields.require(added, "a header defines the same index twice")?;
    }
    series
        .get_mut(&key)
        .ok_or_else(|| fields.invalid("a series of marker segments starts after its first member"))
}

/// Add an MCC marker segment, and return the collections that it completes.
pub(super) fn component_collections(
    fields: &mut Fields<'_>,
    series: &mut HeaderMap<u8, Series>,
) -> Result<Option<Part2SegmentContent>> {
    let position = fields.u16()?;
    let index = fields.u8()?;
    let last = (position == 0).then(|| fields.u16()).transpose()?;
    let count = if position == 0 { fields.u16()? } else { 0 };
    fields.require(count <= 16383, RESERVED)?;
    let member = member(fields, series, index, last, 0, count)?;
    member.append(fields, position, 0)?;
    if !member.complete() {
        return Ok(None);
    }
    let bytes = core::mem::take(&mut member.bytes);
    let mut fields = Fields::new(fields.marker, fields.offset, &bytes);
    let mut outputs = HeaderMap::default();
    let mut collections = Vec::new();
    for _ in 0..member.collections {
        let collection = component_collection(&mut fields)?;
        for output in &collection.outputs {
            fields.require(
                outputs.insert_once(*output, ())?,
                "an MCC marker segment creates one intermediate component twice",
            )?;
        }
        collections.try_append_one(collection)?;
    }
    fields.finish()?;
    Ok(Some(Part2SegmentContent::ComponentCollections {
        index,
        collections,
    }))
}

fn component_collection(fields: &mut Fields<'_>) -> Result<Part2McCollection> {
    let kind = fields.u8()?;
    fields.require(matches!(kind, 0 | 1 | 3), RESERVED)?;
    let inputs = fields.counted_indices()?;
    let outputs = fields.counted_indices()?;
    let [high, offsets, low] = fields.array()?;
    let index = |value: u8| (value != 0).then_some(value);
    let operator = if kind == 3 {
        fields.require(high <= 32, RESERVED)?;
        Part2McOperator::Wavelet {
            wavelet: wavelet_reference(low),
            levels: high,
            origin: fields.u32()?,
        }
    } else {
        fields.require(high & 0xfe == 0, RESERVED)?;
        let reversible = high != 0;
        let array = index(low);
        if kind == 0 {
            Part2McOperator::Dependency { array, reversible }
        } else {
            Part2McOperator::Decorrelation { array, reversible }
        }
    };
    fields.require(
        inputs.len() == outputs.len()
            || matches!(
                operator,
                Part2McOperator::Decorrelation {
                    reversible: false,
                    ..
                }
            ),
        "a component collection must have as many outputs as inputs",
    )?;
    Ok(Part2McCollection {
        inputs,
        outputs,
        operator,
        offsets: index(offsets),
    })
}

/// The run of RLT marker segments in one tile-part header.
pub(super) struct LengthRun {
    /// Where the next member must start.
    pub(super) next: usize,
    /// Descriptors of the members still to come, when the first one is an
    /// index.
    described: Option<VecDeque<u16>>,
    /// The bytes that the first one, when it is an index, gives for all the
    /// others.
    total: u32,
    /// The bytes of the others so far, with their markers.
    bytes: usize,
}

impl LengthRun {
    pub(super) fn complete(&self) -> bool {
        self.described.as_ref().is_none_or(VecDeque::is_empty)
    }

    /// Whether the index, if there is one, gives the size of the others. A
    /// marker segment is its marker and all that follows it (ISO/IEC 15444-1
    /// A.1), so the size counts the marker, Lrlt and Srlt of each.
    pub(super) fn total_agrees(&self) -> bool {
        self.described.is_none() || usize::try_from(self.total) == Ok(self.bytes)
    }
}

pub(super) fn precinct_lengths(
    fields: &mut Fields<'_>,
    run: &mut Option<LengthRun>,
) -> Result<Part2PrecinctLengths> {
    const NUMBERS: &str = "RLT does not hold a whole number of lengths";
    // The marker and Lrlt precede the payload.
    let next = fields.offset + 4 + fields.bytes.len();
    fields.require(
        run.as_ref().is_none_or(|run| run.next == fields.offset),
        "the RLT marker segments of a tile-part header must be contiguous",
    )?;
    let kind = fields.u32()?;
    let bytes = fields.rest();
    let wide = kind == 0x8000_0001;
    fields.require(kind <= 0x8000_0001, RESERVED)?;
    fields.require(
        !bytes.is_empty() && bytes.len().is_multiple_of(if wide { 4 } else { 2 }),
        NUMBERS,
    )?;
    if kind < 0x8000_0000 {
        fields.require(
            run.is_none(),
            "only the first RLT marker segment may describe the others",
        )?;
        let descriptors = big_endian(bytes, u16::from_be_bytes)?;
        *run = Some(LengthRun {
            next,
            described: Some(VecDeque::from(
                descriptors.iter().copied().collect_header()?,
            )),
            total: kind,
            bytes: 0,
        });
        return Ok(Part2PrecinctLengths::Index {
            total_bytes: kind,
            descriptors,
        });
    }
    let lengths: Vec<u32> = if wide {
        big_endian(bytes, u32::from_be_bytes)?
    } else {
        big_endian(bytes, |bytes| u32::from(u16::from_be_bytes(bytes)))?
    };
    let run = run.get_or_insert(LengthRun {
        next,
        described: None,
        total: 0,
        bytes: 0,
    });
    run.bytes = run.bytes.saturating_add(next - fields.offset);
    run.next = next;
    if let Some(described) = &mut run.described {
        fields.require(
            described.pop_front().is_some_and(|descriptor| {
                usize::from(descriptor >> 1) == lengths.len() && (descriptor & 1 != 0) == wide
            }),
            "an RLT marker segment differs from its description",
        )?;
    }
    Ok(Part2PrecinctLengths::Lengths(lengths))
}

/// The fields of SOT, with the widths that precinct-dependent quantisation
/// gives them when `extended`.
pub(super) struct StartOfTilePart {
    pub(super) tile_index: u16,
    pub(super) length: Option<u32>,
    pub(super) part: u16,
    pub(super) total: Option<u16>,
}

pub(super) fn start_of_tile_part(
    payload: &[u8],
    offset: usize,
    extended: bool,
) -> Result<StartOfTilePart> {
    let mut fields = Fields::new(Marker::Sot, offset, payload);
    // The extended table of A.2.2 widens TPsot and TNsot to 16 bits, which
    // needs an Lsot of 12, but prints 10.
    if extended && payload.len() == 8 {
        return Err(fields.refuse(Part2Extension::PrecinctDependentQuantisation));
    }
    let tile_index = fields.u16()?;
    let length = fields.u32()?;
    let (part, total, reserved) = if extended {
        (fields.u16()?, fields.u16()?, u16::MAX)
    } else {
        let [part, total] = fields.array()?;
        (u16::from(part), u16::from(total), u16::from(u8::MAX))
    };
    fields.finish()?;
    fields.require(
        tile_index != u16::MAX && part != reserved,
        "SOT uses a reserved tile or tile-part index",
    )?;
    Ok(StartOfTilePart {
        tile_index,
        length: (length != 0).then_some(length),
        part,
        total: (total != 0).then_some(total),
    })
}

/// A key that no two segments of the same marker may share in one header, or
/// `None` where Annex A lets a header repeat the segment.
pub(super) fn uniqueness_key(content: &Part2SegmentContent) -> Option<u64> {
    let selector = |component: Option<u16>| component.map_or(u64::MAX, u64::from);
    Some(match content {
        Part2SegmentContent::CodingStyle(style) => selector(style.component),
        Part2SegmentContent::Quantisation { component, .. }
        | Part2SegmentContent::NonLinearity { component, .. } => selector(*component),
        Part2SegmentContent::RegionOfInterest(region) => match region.shape {
            Part2RegionShape::MaximumShift => selector(region.component),
            _ => return None,
        },
        Part2SegmentContent::VisualMasking(masking) => selector(masking.component),
        Part2SegmentContent::DownsamplingStyle { index, .. }
        | Part2SegmentContent::DecompositionStyle { index, .. }
        | Part2SegmentContent::ComponentCollections { index, .. } => u64::from(*index),
        Part2SegmentContent::Kernel(kernel) => u64::from(kernel.index),
        Part2SegmentContent::TransformArray { index, kind, .. } => {
            u64::from(array_key(*index, *kind))
        }
        Part2SegmentContent::PrecinctQuantisation(precinct) => {
            u64::from(precinct.component.unwrap_or(0)) << 32
                | u64::from(precinct.resolution_level) << 16
                | u64::from(precinct.precinct)
        }
        Part2SegmentContent::ProgressionChanges(_)
        | Part2SegmentContent::DcOffsets(_)
        | Part2SegmentContent::ComponentBitDepths(_)
        | Part2SegmentContent::ComponentTransformOrder(_) => 0,
        Part2SegmentContent::PrecinctLengths(_) => return None,
    })
}

/// Report each extension that a segment uses.
pub(super) fn extensions(content: &Part2SegmentContent, report: &mut dyn FnMut(Part2Extension)) {
    match content {
        Part2SegmentContent::CodingStyle(style) => {
            if matches!(
                style.component_transform,
                Some(
                    Part2ComponentTransform::Array
                        | Part2ComponentTransform::Wavelet
                        | Part2ComponentTransform::ArrayAndWavelet
                )
            ) {
                report(Part2Extension::MultipleComponentTransform);
            }
            if matches!(style.decomposition, Part2Decomposition::Style(_)) {
                report(Part2Extension::ArbitraryDecomposition);
            }
            // An ATK marker segment names the category of its own kernel.
            if style.single_sample_overlap.is_some() {
                report(Part2Extension::SingleSampleOverlap);
            }
            if style.component.is_none() && style.style & 0x18 != 0 {
                report(Part2Extension::CodeBlockAnchor);
            }
            if style.bypass_delay.is_some() {
                report(Part2Extension::BlockCoderExtensions);
            }
            if style.progression == Some(Part2Progression::Prcl) {
                report(Part2Extension::PrclProgression);
            }
        }
        Part2SegmentContent::ProgressionChanges(changes) => {
            if changes
                .iter()
                .any(|change| change.progression == Part2Progression::Prcl)
            {
                report(Part2Extension::PrclProgression);
            }
        }
        Part2SegmentContent::Quantisation { values, .. } => quantisation_extension(values, report),
        Part2SegmentContent::RegionOfInterest(region) => {
            if region.wide_selector
                || region.component.is_none()
                || region.shape != Part2RegionShape::MaximumShift
            {
                report(Part2Extension::ArbitraryRegionOfInterest);
            }
        }
        Part2SegmentContent::DcOffsets(_) => report(Part2Extension::VariableDcOffset),
        Part2SegmentContent::VisualMasking(_) => report(Part2Extension::VisualMasking),
        Part2SegmentContent::DownsamplingStyle { .. }
        | Part2SegmentContent::DecompositionStyle { .. } => {
            report(Part2Extension::ArbitraryDecomposition);
        }
        Part2SegmentContent::Kernel(kernel) => report(if kernel.whole_sample_symmetric {
            Part2Extension::WholeSampleSymmetricKernel
        } else {
            Part2Extension::ArbitraryKernel
        }),
        Part2SegmentContent::ComponentBitDepths(_)
        | Part2SegmentContent::TransformArray { .. }
        | Part2SegmentContent::ComponentCollections { .. }
        | Part2SegmentContent::ComponentTransformOrder(_) => {
            report(Part2Extension::MultipleComponentTransform);
        }
        Part2SegmentContent::NonLinearity { .. } => {
            report(Part2Extension::NonLinearPointTransform);
        }
        Part2SegmentContent::PrecinctQuantisation(precinct) => {
            report(Part2Extension::PrecinctDependentQuantisation);
            quantisation_extension(&precinct.values, report);
        }
        Part2SegmentContent::PrecinctLengths(_) => report(Part2Extension::PrecinctLengths),
    }
}

fn quantisation_extension(values: &Part2Quantisation, report: &mut dyn FnMut(Part2Extension)) {
    match values.style {
        Part2QuantisationStyle::None
        | Part2QuantisationStyle::ScalarDerived
        | Part2QuantisationStyle::ScalarExpounded => {}
        Part2QuantisationStyle::DeadzoneAndStepDerived
        | Part2QuantisationStyle::DeadzoneDerived
        | Part2QuantisationStyle::DeadzoneExpounded => {
            report(Part2Extension::VariableScalarQuantisation);
        }
        Part2QuantisationStyle::TrellisDerived | Part2QuantisationStyle::TrellisExpounded => {
            report(Part2Extension::TrellisCodedQuantisation);
        }
    }
}

/// What the component and index references of a header may name.
pub(super) struct ReferenceScope<'a> {
    /// The definitions that apply to the header, nearest first.
    pub(super) definitions: [&'a Definitions; 2],
    /// Csiz.
    pub(super) codestream_components: usize,
    /// The components that CBD declares, when there is one.
    pub(super) reconstructed_components: Option<usize>,
}

/// Check that what a segment refers to exists.
pub(super) fn check_references(
    segment: &Part2Segment,
    header: &Part2Header,
    scope: &ReferenceScope<'_>,
) -> Result<()> {
    let fields = Fields::new(segment.marker, segment.offset, &[]);
    let defined = |found: &dyn Fn(&Definitions) -> bool| {
        fields.require(
            scope
                .definitions
                .iter()
                .any(|definitions| found(definitions)),
            "the marker segment refers to an index that no applicable header defines",
        )
    };
    let wavelet = |reference| match reference {
        Part2WaveletReference::Kernel(index) => {
            defined(&|definitions| definitions.kernels.get(&index).is_some())
        }
        _ => Ok(()),
    };
    let array = |index: Option<u8>, kind| {
        index.map_or(Ok(()), |index| {
            defined(&|definitions| definitions.arrays.get(&array_key(index, kind)).is_some())
        })
    };
    let component = |component: Option<u16>, count: usize| {
        fields.require(
            component.is_none_or(|component| usize::from(component) < count),
            COMPONENT_RANGE,
        )
    };
    match &segment.content {
        Part2SegmentContent::CodingStyle(style) => {
            wavelet(style.wavelet)?;
            if let Part2Decomposition::Style(index) = style.decomposition {
                defined(&|definitions| {
                    if header.tile_index.is_some() {
                        definitions.decompositions.get(&index).is_some()
                    } else {
                        definitions.downsamplings.get(&index).is_some()
                    }
                })?;
            }
            fields.require(
                scope.reconstructed_components.is_some()
                    || matches!(
                        style.component_transform,
                        None | Some(Part2ComponentTransform::None | Part2ComponentTransform::Part1)
                    ),
                "a Part 2 multiple component transformation needs a CBD marker segment",
            )
        }
        Part2SegmentContent::RegionOfInterest(region) => {
            component(region.component, scope.codestream_components)
        }
        Part2SegmentContent::VisualMasking(masking) => {
            component(masking.component, scope.codestream_components)
        }
        Part2SegmentContent::NonLinearity {
            component: index, ..
        } => component(
            *index,
            scope
                .reconstructed_components
                .unwrap_or(scope.codestream_components),
        ),
        Part2SegmentContent::ComponentCollections { collections, .. } => {
            collections.iter().try_for_each(|collection| {
                array(collection.offsets, Part2ArrayKind::Offset)?;
                match collection.operator {
                    Part2McOperator::Dependency { array: index, .. } => {
                        array(index, Part2ArrayKind::Dependency)
                    }
                    Part2McOperator::Decorrelation { array: index, .. } => {
                        array(index, Part2ArrayKind::Decorrelation)
                    }
                    Part2McOperator::Wavelet {
                        wavelet: reference, ..
                    } => wavelet(reference),
                }
            })
        }
        Part2SegmentContent::ComponentTransformOrder(stages) => {
            stages.iter().try_for_each(|index| {
                defined(&|definitions| definitions.collections.get(index).is_some())
            })
        }
        _ => Ok(()),
    }
}
