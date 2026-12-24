//! The extensions of ISO/IEC 15444-2 that the encoder writes: point
//! transforms (Annex K), DC offsets (Annex B), deadzone adjustments (Annex C),
//! trellis coded quantisation (Annex D), whose quantiser is in `trellis.rs`,
//! arbitrary decomposition and wavelet kernels (Annexes F and G), which are in
//! `decomposition.rs` and `wavelet.rs`, component decorrelation (Annex J),
//! which is in `arrays.rs`, and the start of the arithmetic coding bypass
//! (Annex P).
//!
//! [`GeneralEncodePart2`] is what a caller asks for. [`Coded`] is what it
//! makes of one component: the depth that SIZ declares and that everything
//! after the point transform works in, and what its samples and coefficients
//! go through. [`Samples`] maps the caller's samples to that depth.
//!
//! Clauses and PDF pages in this module are those of ISO/IEC 15444-2:2021,
//! retrieval revision `cfb91bb6371f797e23b4a589faa555746fef4be6`.
//! `docs/part2-encoding.md` records the model and the readings chosen.

use alloc::vec::Vec;
use core::mem::size_of;

use super::{
    Execution, GeneralEncodeCodeBlockStyle, GeneralEncodeComponent, GeneralEncodeComponentStage,
    GeneralEncodeDecomposition, GeneralEncodeError, GeneralEncodeImage, GeneralEncodeKernel,
    GeneralEncodeLayers, GeneralEncodeOptions, GeneralEncodeQuantization, MAX_PRECISION, Result,
    Steps, SubBand, check_limit, invalid, numbered, put_u16, put_u32, reserve,
};
use crate::part2::Part2ComponentDepth;
use crate::part2::block_coder::PART1_BYPASS_BITPLANE;
use crate::part2::point_transform::{Curve, PointFunction};

const DCO: u16 = 0xff70;
const NLT: u16 = 0xff76;
/// Bits of Rsiz (Table A.2, PDF page 27).
const PART2: u16 = 1 << 15;
const VARIABLE_DC_OFFSET: u16 = 1;
const VARIABLE_SCALAR_QUANTISATION: u16 = 1 << 1;
const TRELLIS_CODED_QUANTISATION: u16 = 1 << 2;
const ARBITRARY_DECOMPOSITION: u16 = 1 << 5;
const SYMMETRIC_KERNEL: u16 = 1 << 7;
const MULTIPLE_COMPONENT_TRANSFORMS: u16 = 1 << 8;
const NON_LINEAR_TRANSFORM: u16 = 1 << 9;
/// There is a CAP marker segment (Table A.2, note d).
const EXTENDED: u16 = 1 << 14;
/// The bit of Pcap for Ccap2, and the bit of Ccap2 for a bypass start
/// (A.3.13, PDF page 51).
const PCAP_PART2: u32 = 1 << (32 - 2);
const BLOCK_CODER: u16 = 1 << 15;

/// The widest samples that a point transform takes, as the decoder returns.
const MAX_TRANSFORMED_BITS: u8 = 32;
/// The most values in a table: Npoints less one is at most 8191 (Table A.46,
/// PDF page 48).
const MAX_TABLE_VALUES: usize = 8192;
/// The most bytes that the NLT marker segments may take together. A table that
/// all components share is written once.
const MAX_POINT_TRANSFORM_BYTES: u64 = 1 << 24;
/// Samples of at most so many bits are looked up in a table of all of them
/// where a tile-component has as many.
const MAX_TABULATED_BITS: u8 = 16;
/// Samples transformed between two checks of the stop flag.
const SAMPLES_BETWEEN_CHECKS: u32 = 1 << 12;

/// The extensions of ISO/IEC 15444-2 to encode with. The default uses none,
/// and the codestream is then one of Part 1 or Part 15.
///
/// Rsiz declares an extension only where the codestream uses it. The
/// [Part 2 encoding guide](https://github.com/emuella/emuella-j2k/blob/main/docs/part2-encoding.md)
/// says what may stand beside what. No extension goes with a cinema
/// [`GeneralEncodeProfile`](super::GeneralEncodeProfile), nor into a JP2 or JPH
/// file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodePart2<'a> {
    /// A DC offset for each component in the place of the Part 1 level shift,
    /// or `None` to keep that.
    pub dc_offsets: Option<GeneralEncodeDcOffsets<'a>>,
    /// What each component uses, in component order, or none if no component
    /// uses any.
    pub components: &'a [GeneralEncodePart2Component<'a>],
    /// The stages in which a decoder makes the image's components from those of
    /// the codestream, the first one first, or none where they are the same
    /// (Annex J). Without them every component is one of both.
    ///
    /// The encoder codes the components that these stages make the image of,
    /// or the nearest to it by least squares where there are fewer. Codestream
    /// component `i` takes its quantisation, guard bits, coding and region from
    /// component `i` of the image, and its deadzone, trellis, decomposition and
    /// kernel from entry `i` of [`components`](Self::components). [`component_depths`] tells the
    /// depths that its steps are relative to.
    ///
    /// [`component_depths`]: super::component_depths
    pub component_stages: &'a [GeneralEncodeComponentStage<'a>],
    /// Where the raw coding passes of code-blocks in the style
    /// [`GeneralEncodeCodeBlockStyle::BYPASS`] start, or `None` for the place
    /// that Part 1 gives. It is one for all components, and at least one of
    /// them must have such code-blocks.
    ///
    /// [`GeneralEncodeCodeBlockStyle::BYPASS`]: super::GeneralEncodeCodeBlockStyle::BYPASS
    pub bypass_start: Option<GeneralEncodeBypassStart>,
}

/// Where code-blocks in the style
/// [`GeneralEncodeCodeBlockStyle::BYPASS`](super::GeneralEncodeCodeBlockStyle::BYPASS)
/// go over to raw bits for their significance propagation and magnitude
/// refinement passes (Annex P, PDF pages 402 and 403). Bit-planes are counted
/// from the one that holds the block's most significant bit. Part 1 starts at
/// the fifth.
///
/// The earlier the start, the less arithmetic coding there is to do and to
/// undo. Raw bits are not compressed, which costs bytes where the image has any
/// order at that bit-plane. A start changes nothing that the codestream decodes
/// to with every coding pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeBypassStart {
    /// At the second.
    SecondBitplane,
    /// At the third.
    ThirdBitplane,
    /// At the fourth.
    FourthBitplane,
}

impl GeneralEncodeBypassStart {
    /// The bits of SXcod (Table A.11bis, PDF page 30).
    const fn code(self) -> u16 {
        match self {
            Self::SecondBitplane => 1,
            Self::ThirdBitplane => 2,
            Self::FourthBitplane => 3,
        }
    }
}

impl<'a> GeneralEncodePart2<'a> {
    /// Returns these extensions with a DC offset for each component.
    #[must_use]
    pub const fn with_dc_offsets(mut self, dc_offsets: GeneralEncodeDcOffsets<'a>) -> Self {
        self.dc_offsets = Some(dc_offsets);
        self
    }

    /// Returns these extensions with `components` replaced.
    #[must_use]
    pub const fn with_components(
        mut self,
        components: &'a [GeneralEncodePart2Component<'a>],
    ) -> Self {
        self.components = components;
        self
    }

    /// Returns these extensions with `component_stages` replaced.
    #[must_use]
    pub const fn with_component_stages(
        mut self,
        component_stages: &'a [GeneralEncodeComponentStage<'a>],
    ) -> Self {
        self.component_stages = component_stages;
        self
    }

    /// Returns these extensions with a `bypass_start`.
    #[must_use]
    pub const fn with_bypass_start(mut self, bypass_start: GeneralEncodeBypassStart) -> Self {
        self.bypass_start = Some(bypass_start);
        self
    }

    /// The bit-plane, counted from one, in which the bypass starts.
    pub(super) fn bypass_from(&self) -> u8 {
        self.bypass_start
            .map_or(PART1_BYPASS_BITPLANE, |start| 1 + start.code() as u8)
    }

    /// SXcod, if COD has one (A.2.3, PDF page 28).
    pub(super) fn extended_coding_style(&self) -> Option<u16> {
        self.bypass_start.map(GeneralEncodeBypassStart::code)
    }

    /// The bit of Pcap and the value of Ccap2, if CAP has one.
    pub(super) fn extended_capability(&self) -> Option<(u32, u16)> {
        self.bypass_start.map(|_| (PCAP_PART2, BLOCK_CODER))
    }

    /// Whether a codestream with these is one of Part 2.
    #[must_use]
    pub fn is_used(&self) -> bool {
        self.capabilities() != 0
    }

    /// What Rsiz says of these: zero if none is used (Table A.2).
    pub(super) fn capabilities(&self) -> u16 {
        let mut used = 0;
        if self.dc_offsets.is_some() {
            used |= VARIABLE_DC_OFFSET;
        }
        for component in self.components {
            if component.deadzone.is_used() {
                used |= VARIABLE_SCALAR_QUANTISATION;
            }
            if component.trellis {
                used |= TRELLIS_CODED_QUANTISATION;
            }
            if component.point_transform != GeneralEncodePointTransform::None {
                used |= NON_LINEAR_TRANSFORM;
            }
            if component
                .decomposition
                .is_some_and(|decomposition| decomposition.is_used())
            {
                used |= ARBITRARY_DECOMPOSITION;
            }
            if component.kernel.is_some() {
                used |= SYMMETRIC_KERNEL;
            }
        }
        if !self.component_stages.is_empty() {
            used |= MULTIPLE_COMPONENT_TRANSFORMS;
        }
        if self.bypass_start.is_some() {
            used |= EXTENDED;
        }
        if used == 0 { 0 } else { PART2 | used }
    }
}

/// What one component uses of ISO/IEC 15444-2. The default is nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodePart2Component<'a> {
    /// How the decoder turns what is coded into the component's samples.
    pub point_transform: GeneralEncodePointTransform<'a>,
    /// How wide the quantiser's zero bin is.
    pub deadzone: GeneralEncodeDeadzone<'a>,
    /// Whether a trellis chooses the indices of the quantiser (Annex D, PDF
    /// pages 57 to 61). It needs quantisation, and no deadzone adjustment goes
    /// with it.
    ///
    /// The steps are those that the codestream names, as without a trellis. A
    /// decoder that has every coding pass of a code-block places each
    /// coefficient as if the step were half as large, though the indices have
    /// no more bits. From fewer passes it has no more than a quantiser of twice
    /// the step would give, so a code-block that ends early gains nothing.
    /// High-throughput code-blocks end with their cleanup pass even where
    /// refinement passes are asked for, unless layers have targets.
    pub trellis: bool,
    /// How the wavelet transform divides the component into sub-bands, or
    /// `None` to split every level both ways once, as Part 1 does.
    pub decomposition: Option<GeneralEncodeDecomposition<'a>>,
    /// The wavelet kernel, or `None` for that of Part 1 which goes with the
    /// quantisation.
    pub kernel: Option<GeneralEncodeKernel<'a>>,
}

impl<'a> GeneralEncodePart2Component<'a> {
    /// Returns this component with `point_transform` replaced.
    #[must_use]
    pub const fn with_point_transform(
        mut self,
        point_transform: GeneralEncodePointTransform<'a>,
    ) -> Self {
        self.point_transform = point_transform;
        self
    }

    /// Returns this component with `deadzone` replaced.
    #[must_use]
    pub const fn with_deadzone(mut self, deadzone: GeneralEncodeDeadzone<'a>) -> Self {
        self.deadzone = deadzone;
        self
    }

    /// Returns this component with `trellis` replaced.
    #[must_use]
    pub const fn with_trellis(mut self, trellis: bool) -> Self {
        self.trellis = trellis;
        self
    }

    /// Returns this component with a `decomposition`.
    #[must_use]
    pub const fn with_decomposition(
        mut self,
        decomposition: GeneralEncodeDecomposition<'a>,
    ) -> Self {
        self.decomposition = Some(decomposition);
        self
    }

    /// Returns this component with a wavelet `kernel`.
    #[must_use]
    pub const fn with_kernel(mut self, kernel: GeneralEncodeKernel<'a>) -> Self {
        self.kernel = Some(kernel);
        self
    }

    /// Whether its wavelet transform is another than those of Part 1.
    pub(super) fn changes_wavelet(&self) -> bool {
        self.kernel.is_some()
            || self
                .decomposition
                .is_some_and(|decomposition| decomposition.is_used())
    }
}

/// The DC offsets of all components, in one of the types that a codestream
/// can hold (Annex B and A.3.1, PDF pages 34, 35, 53 and 54).
///
/// The encoder subtracts a component's offset from its samples, after any
/// point transform, and the decoder adds it again. It takes the place of the
/// Part 1 level shift of unsigned components, which is half their range, and
/// signed components, which have none, are shifted all the same. An offset
/// near the mean of the samples makes the coarsest sub-band small.
///
/// Every offset must be finite, and whole for a component without
/// quantisation. No sample less its offset may lie outside the range of a
/// signed component of [`MAX_PRECISION`] bits. The encoder's own guard bits
/// make room for an offset away from the middle of the range, as far as there
/// are guard bits.
///
/// Two of these are equal when they have the same bytes in the codestream.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum GeneralEncodeDcOffsets<'a> {
    /// Unsigned 8-bit integers.
    Unsigned8(&'a [u8]),
    /// Signed 16-bit integers.
    Signed16(&'a [i16]),
    /// 32-bit floating point.
    Float32(&'a [f32]),
    /// 64-bit floating point.
    Float64(&'a [f64]),
}

impl PartialEq for GeneralEncodeDcOffsets<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unsigned8(own), Self::Unsigned8(other)) => own == other,
            (Self::Signed16(own), Self::Signed16(other)) => own == other,
            (Self::Float32(own), Self::Float32(other)) => own
                .iter()
                .map(|value| value.to_bits())
                .eq(other.iter().map(|value| value.to_bits())),
            (Self::Float64(own), Self::Float64(other)) => own
                .iter()
                .map(|value| value.to_bits())
                .eq(other.iter().map(|value| value.to_bits())),
            _ => false,
        }
    }
}

impl Eq for GeneralEncodeDcOffsets<'_> {}

impl GeneralEncodeDcOffsets<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Unsigned8(values) => values.len(),
            Self::Signed16(values) => values.len(),
            Self::Float32(values) => values.len(),
            Self::Float64(values) => values.len(),
        }
    }

    /// Exact in `f64`, whatever the type.
    fn get(&self, component: usize) -> Option<f64> {
        match self {
            Self::Unsigned8(values) => values.get(component).copied().map(f64::from),
            Self::Signed16(values) => values.get(component).copied().map(f64::from),
            Self::Float32(values) => values.get(component).copied().map(f64::from),
            Self::Float64(values) => values.get(component).copied(),
        }
    }

    /// Sdco, which names the type, and the bytes of one offset (Table A.21,
    /// PDF page 35).
    const fn style(&self) -> (u8, usize) {
        match self {
            Self::Unsigned8(_) => (0, 1),
            Self::Signed16(_) => (1, 2),
            Self::Float32(_) => (2, 4),
            Self::Float64(_) => (3, 8),
        }
    }

    /// Ldco (Equation A-1, PDF page 34).
    fn segment_length(&self) -> usize {
        3 + self.style().1 * self.len()
    }

    fn put(&self, output: &mut Vec<u8>) {
        put_u16(output, DCO);
        put_u16(output, self.segment_length() as u16);
        output.push(self.style().0);
        match self {
            Self::Unsigned8(values) => output.extend(*values),
            Self::Signed16(values) => {
                output.extend(values.iter().flat_map(|value| value.to_be_bytes()));
            }
            Self::Float32(values) => {
                output.extend(values.iter().flat_map(|value| value.to_be_bytes()));
            }
            Self::Float64(values) => {
                output.extend(values.iter().flat_map(|value| value.to_be_bytes()));
            }
        }
    }
}

/// How the decoder turns what is coded into a component's samples (Annex K,
/// PDF pages 146 to 150).
///
/// The component describes the samples of the image, which a decoder returns:
/// of 1 to 32 bits under [`Gamma`](Self::Gamma) and [`Table`](Self::Table).
/// The transform names the depth that is coded, 1 to [`MAX_PRECISION`] bits.
/// The step sizes, the component transform and the guard bits all go by that
/// one.
///
/// The parameters are those of the decoder's transform, as the codestream
/// holds them. The encoder codes for each sample the middle one of the values
/// that the decoder turns into it, or, where there is none, the value that it
/// turns into the nearest sample, the lower of two. So a sample that the
/// transform can give comes back unchanged without quantisation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodePointTransform<'a> {
    /// The samples are coded as they are.
    #[default]
    None,
    /// A power function with a linear piece near zero, for components that are
    /// not signed.
    Gamma(GeneralEncodeGamma),
    /// Straight lines between the values of a table.
    Table(GeneralEncodePointTable<'a>),
    /// Negative samples, which are two's complement, are coded as if their
    /// bits other than the sign were a magnitude. Neither the depth, of up to
    /// [`MAX_PRECISION`] bits, nor the sign changes. It suits planes of
    /// sign-magnitude samples that are declared as two's complement ones.
    SignMagnitude,
}

/// The gamma transform of Equations K-2 to K-5 (PDF pages 147 and 148).
///
/// On scales from zero to one, the decoder gives `y / S` for a coded value `y`
/// up to `T`, and `((y + B) / A)^(1 / E)` above. Each parameter has 24 bits:
/// a whole part of eight, then a fraction of sixteen in units of 1/65535. `E`,
/// `S` and `A` must not be zero, and the second piece must not start below the
/// end of the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeGamma {
    /// `E`.
    pub exponent: u32,
    /// `S`.
    pub toe_slope: u32,
    /// `T`.
    pub threshold: u32,
    /// `A`.
    pub continuity_a: u32,
    /// `B`.
    pub continuity_b: u32,
    /// The depth that is coded.
    pub coded_bits: u8,
}

impl GeneralEncodeGamma {
    /// `E`, `S`, `T`, `A` and `B`, in that order, and the depth that is coded.
    #[must_use]
    pub const fn new(parameters: [u32; 5], coded_bits: u8) -> Self {
        let [exponent, toe_slope, threshold, continuity_a, continuity_b] = parameters;
        Self {
            exponent,
            toe_slope,
            threshold,
            continuity_a,
            continuity_b,
            coded_bits,
        }
    }

    const fn parameters(&self) -> [u32; 5] {
        [
            self.exponent,
            self.toe_slope,
            self.threshold,
            self.continuity_a,
            self.continuity_b,
        ]
    }
}

/// The table transform of Equations K-6 to K-9 (PDF pages 148 and 149).
///
/// The values lie at equal distances from `minimum` to `maximum`, fractions
/// of the coded range in units of 1 / (2^32 - 1). Below and above those the
/// first and the last hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodePointTable<'a> {
    /// The coded value of the first entry.
    pub minimum: u32,
    /// The coded value of the last entry, above `minimum`.
    pub maximum: u32,
    /// Bits of each entry, 1 to 32.
    pub precision: u8,
    /// Two to 8192 values that never fall, and no more than the coded depth
    /// can take. They run from the least sample at zero to the largest at
    /// 2^`precision` - 1.
    pub values: &'a [u32],
    /// The depth that is coded.
    pub coded_bits: u8,
    /// Whether what is coded is signed.
    pub coded_signed: bool,
}

impl<'a> GeneralEncodePointTable<'a> {
    /// A table over the whole coded range, which is not signed.
    #[must_use]
    pub const fn new(precision: u8, values: &'a [u32], coded_bits: u8) -> Self {
        Self {
            minimum: 0,
            maximum: u32::MAX,
            precision,
            values,
            coded_bits,
            coded_signed: false,
        }
    }

    /// Returns this table from `minimum` to `maximum` of the coded range.
    #[must_use]
    pub const fn with_range(mut self, minimum: u32, maximum: u32) -> Self {
        self.minimum = minimum;
        self.maximum = maximum;
        self
    }

    /// Returns this table with `coded_signed` replaced.
    #[must_use]
    pub const fn with_coded_signed(mut self, coded_signed: bool) -> Self {
        self.coded_signed = coded_signed;
        self
    }

    /// The bytes of one entry (Table A.46).
    const fn entry_bytes(&self) -> usize {
        match self.precision {
            0..=8 => 1,
            9..=16 => 2,
            _ => 4,
        }
    }
}

/// How the zero bin of the quantiser differs from that of Part 1 (Annex C, PDF
/// pages 55 and 56). It needs quantisation.
///
/// An adjustment `n` is in units of 2^-15, and is the 16-bit integer that the
/// codestream holds. The bin that is quantised to zero reaches `1 - n / 2^15`
/// steps to either side: one step at zero, as in Part 1, nearly none at 32767
/// and two at -32768. All other bins stay one step wide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeDeadzone<'a> {
    /// That of Part 1.
    #[default]
    Standard,
    /// One adjustment for every sub-band.
    Derived(i16),
    /// One for each sub-band, in the order of
    /// [`GeneralEncodeQuantization::ScalarExpounded`], which it needs: the
    /// codestream has no way to say this beside a derived step.
    Expounded(&'a [i16]),
}

impl GeneralEncodeDeadzone<'_> {
    /// Whether any adjustment is other than zero. Where none is, the segments
    /// of Part 1 say all that there is to say (C.1, PDF page 55).
    pub(super) fn is_used(&self) -> bool {
        match self {
            Self::Standard => false,
            Self::Derived(adjustment) => *adjustment != 0,
            Self::Expounded(adjustments) => adjustments.iter().any(|adjustment| *adjustment != 0),
        }
    }

    /// The adjustment of a sub-band, which [`GeneralEncodePart2::check`] made
    /// sure there is.
    pub(super) fn adjustment(&self, band: &SubBand) -> i16 {
        match self {
            Self::Standard => 0,
            Self::Derived(adjustment) => *adjustment,
            Self::Expounded(adjustments) => adjustments[usize::from(band.number)],
        }
    }
}

/// The quantiser index of a coefficient of `value` steps (Equation C-4, PDF
/// page 55). It saturates at a magnitude that no guard bits admit.
pub(super) fn quantiser_index(value: f64, adjustment: i16) -> i32 {
    // The cast truncates, which is the floor of what is not negative.
    let magnitude = (value.abs() + f64::from(adjustment) / 32768.0).max(0.0);
    magnitude.copysign(value) as i32
}

/// How a component is coded once Part 2 has had its say.
#[derive(Clone, Copy)]
pub(super) struct Coded<'a> {
    /// The depth that SIZ declares.
    pub(super) depth: Part2ComponentDepth,
    /// What the decoder ends with, if the component has a point transform.
    curve: Option<Curve<'a>>,
    /// The DC offset in the place of the Part 1 level shift.
    offset: Option<f64>,
    pub(super) deadzone: GeneralEncodeDeadzone<'a>,
    pub(super) trellis: bool,
    /// The guard bits that the offset, or another of the same component
    /// transform, needs beyond those that hold any input under Part 1.
    pub(super) extra_guard_bits: u8,
    /// The bit-plane, counted from one, in which a bypass starts.
    pub(super) bypass_from: u8,
}

impl<'a> GeneralEncodePart2<'a> {
    /// What these make of the component at `index`. Parameters that
    /// [`check`](Self::check) refuses may give a depth out of range, but do no
    /// other harm.
    pub(super) fn coded(
        &self,
        index: u16,
        image: &GeneralEncodeImage<'a>,
        options: &GeneralEncodeOptions,
    ) -> Coded<'a> {
        let mut coded = self.alone(index, image);
        if options.component_transform && index < 3 && self.dc_offsets.is_some() {
            coded.extra_guard_bits = (0..3)
                .map(|index| self.alone(index, image).extra_guard_bits)
                .fold(0, u8::max);
        }
        coded
    }

    /// The same, whatever the component transform.
    fn alone(&self, index: u16, image: &GeneralEncodeImage<'a>) -> Coded<'a> {
        let place = usize::from(index);
        let own = self.components.get(place).copied().unwrap_or_default();
        let decoded = image.components.get(place).map_or(
            Part2ComponentDepth {
                bits_per_sample: 0,
                signed: false,
            },
            |component| Part2ComponentDepth {
                bits_per_sample: component.bits_per_sample,
                signed: component.signed,
            },
        );
        let coded = |bits_per_sample, signed| Part2ComponentDepth {
            bits_per_sample,
            signed,
        };
        let (depth, function) = match own.point_transform {
            GeneralEncodePointTransform::None => (decoded, PointFunction::None),
            GeneralEncodePointTransform::Gamma(gamma) => (
                coded(gamma.coded_bits, false),
                PointFunction::Gamma(gamma.parameters()),
            ),
            GeneralEncodePointTransform::Table(table) => (
                coded(table.coded_bits, table.coded_signed),
                PointFunction::LookUpTable {
                    minimum: table.minimum,
                    maximum: table.maximum,
                    precision: table.precision,
                    values: table.values,
                },
            ),
            GeneralEncodePointTransform::SignMagnitude => (decoded, PointFunction::SignMagnitude),
        };
        let offset = self.dc_offsets.and_then(|offsets| offsets.get(place));
        Coded {
            depth,
            curve: (function != PointFunction::None).then_some(Curve {
                input: depth,
                output: decoded,
                function,
            }),
            offset,
            deadzone: if own.deadzone.is_used() {
                own.deadzone
            } else {
                GeneralEncodeDeadzone::Standard
            },
            trellis: own.trellis,
            extra_guard_bits: offset.map_or(0, |offset| extra_bits(depth, offset)),
            bypass_from: self.bypass_from(),
        }
    }

    /// Check everything here that needs no sample, for an image whose count of
    /// components is admitted. A component without a point transform that has
    /// too many bits is left to the checks of Part 1.
    pub(super) fn check(
        &self,
        image: &GeneralEncodeImage<'_>,
        options: &GeneralEncodeOptions,
        layers: GeneralEncodeLayers<'_>,
    ) -> Result<()> {
        let count = image.components.len();
        if !self.components.is_empty() && self.components.len() != count {
            return Err(invalid(
                "part2",
                "Part 2 parameters are for every component or for none",
            ));
        }
        for ((index, component), own) in numbered(image).zip(self.components) {
            let refused = |(parameter, message)| GeneralEncodeError::InvalidParameter {
                parameter,
                component: Some(index),
                message,
            };
            check_deadzone(own, component, options).map_err(refused)?;
            check_trellis(own, component).map_err(refused)?;
            check_point_transform(&self.alone(index, image), component).map_err(refused)?;
        }
        check_limit(
            "bytes of point transforms",
            self.point_transform_bytes(image) as u64,
            MAX_POINT_TRANSFORM_BYTES,
        )?;
        // Reading the tables comes after the limit on them.
        for (index, _) in numbered(image).take(self.components.len()) {
            check_curve(&self.alone(index, image)).map_err(|message| {
                GeneralEncodeError::InvalidParameter {
                    parameter: "point_transform",
                    component: Some(index),
                    message,
                }
            })?;
        }
        if let Some(offsets) = self.dc_offsets {
            if offsets.len() != count {
                return Err(invalid(
                    "dc_offsets",
                    "there must be a DC offset for each component",
                ));
            }
            if offsets.segment_length() > usize::from(u16::MAX) {
                return Err(invalid(
                    "dc_offsets",
                    "so many components need DC offsets of a shorter type",
                ));
            }
            for (index, component) in numbered(image) {
                let coded = self.alone(index, image);
                check_offset(&coded, component).map_err(|message| {
                    GeneralEncodeError::InvalidParameter {
                        parameter: "dc_offsets",
                        component: Some(index),
                        message,
                    }
                })?;
            }
        }
        let bypasses = |component: &GeneralEncodeComponent<'_>| {
            let style = component.coding(options).code_block_style;
            style.contains(GeneralEncodeCodeBlockStyle::BYPASS)
        };
        if self.bypass_start.is_some() && !image.components.iter().any(bypasses) {
            return Err(invalid(
                "bypass_start",
                "no component has code-blocks with a bypass to start",
            ));
        }
        let changes_distortion =
            self.capabilities() & (NON_LINEAR_TRANSFORM | VARIABLE_SCALAR_QUANTISATION) != 0;
        if changes_distortion
            && !matches!(
                layers,
                GeneralEncodeLayers::One | GeneralEncodeLayers::Passes(_)
            )
        {
            return Err(invalid(
                "quality_layers",
                "layers of a target size or quality do not count the errors that a Part 2 point transform or deadzone makes in the image",
            ));
        }
        let mut wavelets = image.components.iter().zip(self.components);
        if matches!(layers, GeneralEncodeLayers::PsnrMillidecibels(_))
            && wavelets.any(|(component, own)| {
                component.quantization.is_reversible() && own.changes_wavelet()
            })
        {
            return Err(invalid(
                "quality_layers",
                "layers of a target quality do not count the rounding of a reversible transform that Part 2 changes",
            ));
        }
        Ok(())
    }

    /// Check the point transform of one component alone, as [`check`](Self::check)
    /// does.
    pub(super) fn check_point_transform(
        &self,
        index: u16,
        image: &GeneralEncodeImage<'_>,
    ) -> Result<()> {
        let coded = self.alone(index, image);
        let refused = |(parameter, message)| GeneralEncodeError::InvalidParameter {
            parameter,
            component: Some(index),
            message,
        };
        if let Some(component) = image.components.get(usize::from(index)) {
            check_point_transform(&coded, component).map_err(refused)?;
        }
        check_curve(&coded).map_err(|message| refused(("point_transform", message)))
    }

    /// Working bytes for the table that transforms the `samples` samples that
    /// a tile has of a component.
    pub(super) fn table_bytes(&self, index: u16, bits_per_sample: u8, samples: u64) -> u64 {
        let transformed = self
            .components
            .get(usize::from(index))
            .is_some_and(|own| own.point_transform != GeneralEncodePointTransform::None);
        if transformed && is_tabulated(bits_per_sample, samples) {
            size_of::<i32>() as u64 * (1 << bits_per_sample)
        } else {
            0
        }
    }

    /// The point transforms to write, each with the component that Cnlt names
    /// or 65535 for all (Table A.43, PDF page 47).
    fn point_transforms(
        &self,
        image: &GeneralEncodeImage<'_>,
    ) -> impl Iterator<Item = (u16, &'a GeneralEncodePointTransform<'a>, u8)> {
        // BDnlt: the depth and sign of what is decoded.
        fn depth(component: &GeneralEncodeComponent<'_>) -> u8 {
            component.bits_per_sample.wrapping_sub(1) | (u8::from(component.signed) << 7)
        }
        let shared = self.components.split_first().is_some_and(|(first, rest)| {
            let first_depth = image.components.first().map(depth);
            image
                .components
                .iter()
                .all(|component| Some(depth(component)) == first_depth)
                && rest
                    .iter()
                    .all(|other| other.point_transform == first.point_transform)
        });
        self.components
            .iter()
            .zip(image.components)
            .zip(0_u16..)
            .take(if shared { 1 } else { usize::MAX })
            .map(move |((own, component), index)| {
                let named = if shared { u16::MAX } else { index };
                (named, &own.point_transform, depth(component))
            })
            .filter(|(_, transform, _)| **transform != GeneralEncodePointTransform::None)
    }

    fn point_transform_bytes(&self, image: &GeneralEncodeImage<'_>) -> usize {
        self.point_transforms(image)
            .map(|(_, transform, _)| 2 + usize::from(transform.segment_length()))
            .sum()
    }

    /// The bytes that [`put_segments`](Self::put_segments) writes.
    pub(super) fn segment_bytes(&self, image: &GeneralEncodeImage<'_>) -> usize {
        self.dc_offsets
            .map_or(0, |offsets| 2 + offsets.segment_length())
            + self.point_transform_bytes(image)
    }

    /// Write DCO (A.3.1, PDF pages 34 and 35) and NLT (A.3.10, PDF pages 46 to
    /// 48) for the main header.
    pub(super) fn put_segments(&self, output: &mut Vec<u8>, image: &GeneralEncodeImage<'_>) {
        if let Some(offsets) = self.dc_offsets {
            offsets.put(output);
        }
        for (component, transform, depth) in self.point_transforms(image) {
            put_u16(output, NLT);
            put_u16(output, transform.segment_length());
            put_u16(output, component);
            output.push(depth);
            transform.put(output);
        }
    }
}

impl GeneralEncodePointTransform<'_> {
    /// Lnlt of an admitted transform (Equation A-7, PDF page 46).
    fn segment_length(&self) -> u16 {
        6 + match self {
            Self::None | Self::SignMagnitude => 0,
            Self::Gamma(_) => 5 * 3,
            Self::Table(table) => {
                // At most 8192 values of four bytes.
                let entries = table.values.len().min(MAX_TABLE_VALUES) * table.entry_bytes();
                2 + 4 + 4 + 1 + entries as u16
            }
        }
    }

    /// Write Tnlt and STnlt (Tables A.43 to A.46, PDF pages 47 and 48).
    fn put(&self, output: &mut Vec<u8>) {
        match self {
            Self::None => output.push(0),
            Self::Gamma(gamma) => {
                output.push(1);
                for parameter in gamma.parameters() {
                    output.extend(&parameter.to_be_bytes()[1..]);
                }
            }
            Self::Table(table) => {
                output.push(2);
                put_u16(output, (table.values.len() - 1) as u16);
                put_u32(output, table.minimum);
                put_u32(output, table.maximum);
                output.push(table.precision);
                let unused = 4 - table.entry_bytes();
                for value in table.values {
                    output.extend(&value.to_be_bytes()[unused..]);
                }
            }
            Self::SignMagnitude => output.push(3),
        }
    }
}

/// Why something is refused, and the parameter at fault.
type Refusal = (&'static str, &'static str);

fn check_deadzone(
    own: &GeneralEncodePart2Component<'_>,
    component: &GeneralEncodeComponent<'_>,
    options: &GeneralEncodeOptions,
) -> core::result::Result<(), Refusal> {
    let message = match (own.deadzone, component.quantization) {
        (GeneralEncodeDeadzone::Standard, _) => return Ok(()),
        // C.1 (PDF page 55).
        (_, GeneralEncodeQuantization::Reversible) => {
            "a deadzone adjustment needs quantisation, which the reversible transform has none of"
        }
        (GeneralEncodeDeadzone::Expounded(adjustments), quantization) => {
            let levels = component.coding(options).decomposition_levels;
            let sub_bands = match &own.decomposition {
                Some(decomposition) => decomposition
                    .sub_bands()
                    .map_err(|message| ("decomposition", message))?,
                None => 1 + 3 * usize::from(levels),
            };
            if adjustments.len() != sub_bands {
                "expounded deadzones need an adjustment for every sub-band"
            } else if matches!(quantization, GeneralEncodeQuantization::ScalarDerived(_)) {
                // Table A.12 (PDF page 32) has no such style.
                "expounded deadzones need expounded steps"
            } else {
                return Ok(());
            }
        }
        (GeneralEncodeDeadzone::Derived(_), _) => return Ok(()),
    };
    Err(("deadzone", message))
}

fn check_trellis(
    own: &GeneralEncodePart2Component<'_>,
    component: &GeneralEncodeComponent<'_>,
) -> core::result::Result<(), Refusal> {
    let message = if !own.trellis {
        return Ok(());
    } else if component.quantization.is_reversible() {
        // D.1 (PDF page 57).
        "a trellis needs quantisation, which the reversible transform has none of"
    } else if own.deadzone.is_used() {
        // Table A.12 (PDF page 32) has no such style.
        "a trellis has no deadzone to adjust"
    } else {
        return Ok(());
    };
    Err(("trellis", message))
}

/// Check a component's point transform as the decoder does (Annex K), without
/// reading the values of a table.
fn check_point_transform(
    coded: &Coded<'_>,
    component: &GeneralEncodeComponent<'_>,
) -> core::result::Result<(), Refusal> {
    let refuse = |message| Err(("point_transform", message));
    let Some(curve) = coded.curve else {
        return Ok(());
    };
    let coded_bits = coded.depth.bits_per_sample;
    if curve.function != PointFunction::SignMagnitude {
        if !(1..=MAX_TRANSFORMED_BITS).contains(&component.bits_per_sample) {
            return Err((
                "bits_per_sample",
                "precision must be 1 to 32 bits under a gamma or table",
            ));
        }
        if !(1..=MAX_PRECISION).contains(&coded_bits) {
            return refuse("the coded precision must be 1 to 27 bits");
        }
    }
    match curve.function {
        PointFunction::None | PointFunction::SignMagnitude => return Ok(()),
        PointFunction::Gamma(parameters) => {
            if component.signed {
                return refuse("a gamma of signed components has no settled scale");
            }
            if parameters.iter().any(|parameter| *parameter >= 1 << 24) {
                return refuse("a gamma parameter has 24 bits");
            }
            let [exponent, slope, _, a, _] = parameters;
            if [exponent, slope, a].contains(&0) {
                return refuse("E, S and A of a gamma must not be zero");
            }
        }
        PointFunction::LookUpTable {
            minimum,
            maximum,
            precision,
            values,
        } => {
            if maximum <= minimum {
                return refuse("a table must end above where it starts");
            }
            if !(1..=32).contains(&precision) {
                return refuse("a table has entries of 1 to 32 bits");
            }
            if !(2..=MAX_TABLE_VALUES).contains(&values.len()) {
                return refuse("a table has 2 to 8192 entries");
            }
            if values.len() as u64 > 1 << coded_bits {
                return refuse("a table must not hold more entries than there are coded values");
            }
        }
    }
    Ok(())
}

/// Check what [`check_point_transform`] left: the values of a table, and that
/// the encoder can search the curve.
fn check_curve(coded: &Coded<'_>) -> core::result::Result<(), &'static str> {
    let Some(curve) = coded.curve else {
        return Ok(());
    };
    match curve.function {
        PointFunction::None | PointFunction::SignMagnitude => return Ok(()),
        PointFunction::Gamma(_) => {}
        PointFunction::LookUpTable {
            precision, values, ..
        } => {
            if values
                .iter()
                .any(|value| u64::from(*value) >> precision != 0)
            {
                return Err("a table entry exceeds its precision");
            }
        }
    }
    if !curve.is_rising() {
        return Err("the decoded samples must not fall where the coded values rise");
    }
    Ok(())
}

fn check_offset(
    coded: &Coded<'_>,
    component: &GeneralEncodeComponent<'_>,
) -> core::result::Result<(), &'static str> {
    let bits = coded.depth.bits_per_sample;
    let Some(offset) = coded.offset else {
        return Ok(());
    };
    if !offset.is_finite() {
        return Err("a DC offset must be finite");
    }
    if component.quantization.is_reversible() && offset % 1.0 != 0.0 {
        return Err("a DC offset must be whole without quantisation");
    }
    // Other checks have refused, or will, a component without a usable depth.
    if (1..=MAX_PRECISION).contains(&bits) && bits + coded.extra_guard_bits > MAX_PRECISION {
        return Err("a DC offset takes samples beyond 27 bits");
    }
    Ok(())
}

/// How many more bits than its depth a component's samples need, less
/// `offset`, for a range that is symmetric about zero.
fn extra_bits(depth: Part2ComponentDepth, offset: f64) -> u8 {
    if !(1..=MAX_PRECISION).contains(&depth.bits_per_sample) {
        return 0;
    }
    let half = depth.half() as f64;
    let least = if depth.signed { -half } else { 0.0 };
    let largest = least + 2.0 * half - 1.0;
    let farthest = (offset - least).max(largest - offset);
    let mut extra = 0;
    let mut reach = half;
    while reach < farthest && extra < MAX_PRECISION {
        reach *= 2.0;
        extra += 1;
    }
    extra
}

fn is_tabulated(bits_per_sample: u8, samples: u64) -> bool {
    (1..=MAX_TABULATED_BITS).contains(&bits_per_sample) && samples >> bits_per_sample != 0
}

impl Coded<'_> {
    /// A component that uses no extension.
    #[cfg(test)]
    pub(super) fn unextended(bits_per_sample: u8, signed: bool) -> Self {
        Self {
            depth: Part2ComponentDepth {
                bits_per_sample,
                signed,
            },
            curve: None,
            offset: None,
            deadzone: GeneralEncodeDeadzone::Standard,
            trellis: false,
            extra_guard_bits: 0,
            bypass_from: PART1_BYPASS_BITPLANE,
        }
    }

    /// Whether the samples need nothing but the Part 1 level shift.
    pub(super) fn has_plain_samples(&self) -> bool {
        self.curve.is_none() && self.offset.is_none()
    }

    /// What is left to subtract from the samples that [`Samples`] gives: the
    /// part of the DC offset below a whole.
    pub(super) fn fraction(&self) -> f64 {
        self.offset.map_or(0.0, |offset| offset - whole(offset))
    }

    /// The coded value for a sample `sample` of the caller's: the forward
    /// point transform.
    fn forward(&self, sample: i64) -> i64 {
        let Some(curve) = self.curve else {
            return sample;
        };
        if curve.function == PointFunction::SignMagnitude {
            // It is its own inverse.
            return curve.at(sample);
        }
        let half = if self.depth.signed {
            self.depth.half()
        } else {
            0
        };
        let least = -half;
        let end = least + 2 * self.depth.half();
        // The first coded value in `from..end` that decodes past what `below`
        // accepts.
        let search = |from: i64, below: &dyn Fn(i64) -> bool| {
            let (mut start, mut stop) = (from, end);
            while start < stop {
                let middle = start + (stop - start) / 2;
                if below(curve.at(middle)) {
                    start = middle + 1;
                } else {
                    stop = middle;
                }
            }
            start
        };
        let first = search(least, &|decoded| decoded < sample);
        if first == end {
            return end - 1;
        }
        let above = curve.at(first);
        if above == sample {
            let past = search(first, &|decoded| decoded <= sample);
            return first + (past - 1 - first) / 2;
        }
        if first == least || above - sample < sample - curve.at(first - 1) {
            first
        } else {
            first - 1
        }
    }
}

/// The offset without its fraction. Admission keeps it within 28 bits.
fn whole(offset: f64) -> f64 {
    offset - offset % 1.0
}

/// Maps the samples of a tile-component from the caller's plane to what the
/// component and wavelet transforms take, less any fraction of the DC offset.
pub(super) struct Samples<'e> {
    coded: Coded<'e>,
    /// The caller's.
    depth: Part2ComponentDepth,
    /// Subtracted from the coded values: the DC offset, or the level shift of
    /// Part 1 without one.
    shift: i64,
    /// What every sample becomes, by its bits, where that saves work.
    table: Vec<i32>,
    execution: &'e Execution<'e>,
    /// Samples transformed since the last check of the stop flag.
    unchecked: u32,
}

impl<'e> Samples<'e> {
    /// For an admitted component with `count` samples in the tile.
    pub(super) fn new(
        coded: &Coded<'e>,
        component: &GeneralEncodeComponent<'_>,
        count: usize,
        execution: &'e Execution<'e>,
    ) -> Result<Self> {
        let depth = Part2ComponentDepth {
            bits_per_sample: component.bits_per_sample,
            signed: component.signed,
        };
        let shift = match coded.offset {
            Some(offset) => whole(offset) as i64,
            None if coded.depth.signed => 0,
            None => coded.depth.half(),
        };
        let mut samples = Self {
            coded: *coded,
            depth,
            shift,
            table: Vec::new(),
            execution,
            unchecked: 0,
        };
        if coded.curve.is_some() && is_tabulated(depth.bits_per_sample, count as u64) {
            let mut table = Vec::new();
            reserve(&mut table, 1 << depth.bits_per_sample)?;
            for bits in 0..1_u32 << depth.bits_per_sample {
                let sample = samples.value(bits);
                table.push(samples.transform(sample)?);
            }
            samples.table = table;
        }
        Ok(samples)
    }

    /// The sample whose low bits, as many as the depth, are `bits`.
    fn value(&self, bits: u32) -> i64 {
        let unused = 64 - u32::from(self.depth.bits_per_sample);
        if self.depth.signed {
            (i64::from(bits) << unused) >> unused
        } else {
            i64::from(bits)
        }
    }

    fn transform(&mut self, sample: i64) -> Result<i32> {
        self.unchecked += 1;
        if self.unchecked == SAMPLES_BETWEEN_CHECKS {
            self.unchecked = 0;
            self.execution.check()?;
        }
        // Admission keeps the difference within the widest precision.
        Ok((self.coded.forward(sample) - self.shift) as i32)
    }

    /// What the `bytes` least significant bytes of `word` become, or `None` if
    /// they are not a sample of the component's depth.
    pub(super) fn get(&mut self, word: u32, bytes: usize) -> Result<Option<i32>> {
        let unused = 64 - 8 * bytes as u32;
        let sample = if self.depth.signed {
            (i64::from(word) << unused) >> unused
        } else {
            i64::from(word)
        };
        let bits = word & (u32::MAX >> (32 - u32::from(self.depth.bits_per_sample)));
        if self.value(bits) != sample {
            return Ok(None);
        }
        match self.table.get(bits as usize) {
            Some(value) => Ok(Some(*value)),
            None => self.transform(sample).map(Some),
        }
    }
}

/// Whether Table A.12 (PDF page 32) can hold a deadzone beside `steps`, and
/// its code for the two: 3 for both derived, 4 for an adjustment for all
/// sub-bands before a step for each, and 5 for a pair for each. A trellis has
/// 9 for a derived step and 10 for a step for each, and no deadzone.
pub(super) fn quantization_style(
    steps: &Steps<'_>,
    deadzone: &GeneralEncodeDeadzone<'_>,
    trellis: bool,
) -> u8 {
    match (steps, deadzone) {
        (Steps::Derived(_), _) if trellis => 9,
        (Steps::Expounded(_), _) if trellis => 10,
        (Steps::Reversible { .. }, _) => 0,
        (Steps::Derived(_), GeneralEncodeDeadzone::Standard) => 1,
        (Steps::Expounded(_), GeneralEncodeDeadzone::Standard) => 2,
        (Steps::Derived(_), _) => 3,
        (Steps::Expounded(_), GeneralEncodeDeadzone::Derived(_)) => 4,
        (Steps::Expounded(_), GeneralEncodeDeadzone::Expounded(_)) => 5,
    }
}

#[cfg(test)]
mod tests;
