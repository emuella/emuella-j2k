//! Project-authored synthetic Part 1 encoder for general-path tests.
//!
//! The encoder exists to exercise the general decode path with constructs the
//! profile-scoped encoders never emit: every progression order, main-header
//! POC volumes, explicit precincts, several quality layers with code-block
//! contributions split across them, SOP and EPH markers, every code-block
//! style, main-header QCC, odd image and tile origins, component subsampling,
//! the reversible 5-3 and irreversible 9-7 transforms with derived or
//! expounded scalar quantisation, both component transforms, tile grids,
//! tile-parts in tile-major or interleaved order, packet headers packed in
//! PPM or PPT, tile-header COD, COC, QCD, QCC and POC, coding styles and
//! quantisation that differ between the components of a tile through
//! main- and tile-header COC and QCC, and Maxshift region-of-interest
//! scaling through main- and tile-header RGN. The 5-3 path
//! is lossless, so decoded samples must equal the input samples exactly; the
//! 9-7 path quantises finely enough that each decoded sample is within one of
//! its input.
//!
//! It is written from ISO/IEC 15444-1:2024 (retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`): Annex A for marker syntax,
//! including A.4.2 (PDF pages 39–40) for tile-parts, A.6 (pages 45–56) for
//! main- and tile-header precedence, A.7.4 and A.7.5 (pages 59–60) for PPM and
//! PPT, and A.8 (pages 60–61) for SOP and EPH with packed headers;
//! Annex B, B.2–B.12 (PDF pages 79–100) for the reference grid,
//! tile-components, sub-band, precinct and code-block partitions, tag trees,
//! packet headers and progression, including the position tests of
//! B.12.1.3–B.12.1.5 (pages 97–98); Annex E, E.1 (pages 129–130) for scalar
//! quantisation and the derived exponents of equation E-5; Annex F, F.4
//! (pages 143–153) for the forward transforms on absolute coordinates with
//! periodic symmetric extension, the length-one rule and the 9-7 lifting
//! parameters of Table F.4; and Annex G for the DC level shift and the forward
//! reversible component transform. Region-of-interest scaling follows A.6.3
//! (PDF pages 51–52) and the Maxshift encoder of H.2 (pages 156–157): a fixed,
//! position-derived set of coefficients is scaled up by 2^s, and every other
//! coefficient must stay below 2^s. The forward irreversible component
//! transform is the exact numerical inverse of the decoder matrix of
//! equations G-12 to G-14, so the round trip isolates the wavelet path.
//! Tier-1 coding uses the crate's own classic encoder. A code-block style
//! with bit 6 set (ISO/IEC 15444-15 clause A.4 and Table A.3, PDF page 37)
//! instead codes every code-block as one HT Cleanup pass with the HT crate's
//! own encoder, placing the Cleanup bit-plane at the least significant plane
//! so the code-block stays lossless; the codestream then carries Rsiz bit 14
//! and a CAP marker declaring the HTONLY set (clauses A.2 and A.3, PDF pages
//! 35–37), with Ccap^15 bits 5, 11 and 12 set only when the spec uses the
//! irreversible transform, tile-header coding state or RGN respectively.
//! Inputs are test-controlled; misuse panics.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;

use crate::ProgressionOrder;
use crate::part2_fixture;
use crate::tier1;

/// One component's original samples, in raster order over its
/// image-component. Samples are `i64` so that unsigned 32-bit components
/// fit; their level-shifted values must fit `i32`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticComponent {
    pub bits_per_sample: u8,
    pub signed: bool,
    pub samples: Vec<i64>,
}

/// One POC progression volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntheticPoc {
    pub resolution_start: u8,
    pub component_start: u16,
    pub layer_end: u16,
    pub resolution_end: u8,
    pub component_end: u16,
    pub progression: ProgressionOrder,
}

/// Scalar quantisation style for the irreversible transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntheticQuantisation {
    /// One step for the lowest sub-band; the others follow equation E-5.
    Derived,
    /// One step per sub-band.
    Expounded,
}

/// Where packet headers are carried (A.7.4, A.7.5 and B.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntheticPacketHeaders {
    /// In the bit stream, before each packet body.
    InBitStream,
    /// In main-header PPM segments, one Nppm series per tile-part.
    Ppm,
    /// In PPT segments of each tile-part header.
    Ppt,
}

/// Packet length marker segments (A.7.2 and A.7.3). Each length covers the
/// packet's SOP marker segment, and its header and EPH marker when they are
/// in the bit stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntheticPacketLengths {
    /// No packet lengths.
    None,
    /// One main-header PLM segment for every tile-part.
    Plm,
    /// One PLT segment in each tile-part header.
    Plt,
    /// Both, declaring the same lengths.
    Both,
}

/// Order of tile-parts in the codestream (A.4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntheticTilePartOrder {
    /// Every tile-part of a tile before the next tile.
    TileMajor,
    /// Tile-part k of every tile before tile-part k + 1 of any tile.
    Interleaved,
}

/// One Maxshift RGN declaration (A.6.3): in the main header when `tile` is
/// `None`, otherwise in the first tile-part header of that tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntheticRoi {
    pub tile: Option<u16>,
    pub component: usize,
    pub shift: u8,
}

/// Tile-header marker segments that override the main header for one tile
/// (A.6, with tile COC over tile COD over main COC over main COD, and the
/// same precedence for QCC and QCD).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticTileOverride {
    pub tile: u16,
    /// The tile's coding parameters. Geometry, sampling and tile-part
    /// fields are ignored.
    pub coding: SyntheticSpec,
    /// Emit a tile COD: every coding field of `coding` applies.
    pub cod: bool,
    /// Emit one tile COC per component: the decomposition levels,
    /// code-block size and style, transform and precincts of `coding` apply.
    pub coc: bool,
    /// Emit a tile QCD for `coding`'s quantisation and guard bits.
    pub qcd: bool,
    /// Emit one tile QCC per component.
    pub qcc: bool,
    /// Tile POC segments, one per tile-part in order. The packets of the
    /// volumes first declared in segment k form tile-part k.
    pub poc_segments: Vec<Vec<SyntheticPoc>>,
    /// Per-component tile COC and QCC, as [`SyntheticSpec::component_coding`].
    pub component_coding: Vec<(usize, SyntheticSpec)>,
}

impl SyntheticTileOverride {
    pub fn new(tile: u16, coding: SyntheticSpec) -> Self {
        Self {
            tile,
            coding,
            cod: false,
            coc: false,
            qcd: false,
            qcc: false,
            poc_segments: Vec::new(),
            component_coding: Vec::new(),
        }
    }
}

/// A band of an arbitrary decomposition (ISO/IEC 15444-2 Annex F): one that is
/// coded, or one that is split, with its parts by ascending index. The first
/// split of a decomposition level leaves out the part with index zero, which
/// the next level splits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyntheticBand {
    Coded,
    /// Into LL, HL, LH and HH.
    Joint(Vec<SyntheticBand>),
    /// Into LX and HX.
    Across(Vec<SyntheticBand>),
    /// Into XL and XH.
    Down(Vec<SyntheticBand>),
}

impl SyntheticBand {
    /// The splits across and down.
    fn directions(&self) -> (bool, bool) {
        (
            matches!(self, Self::Joint(_) | Self::Across(_)),
            matches!(self, Self::Joint(_) | Self::Down(_)),
        )
    }

    fn parts(&self) -> &[Self] {
        match self {
            Self::Coded => &[],
            Self::Joint(parts) | Self::Across(parts) | Self::Down(parts) => parts,
        }
    }
}

/// An arbitrary decomposition, written out in full, and how it is signalled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticDecomposition {
    /// What stands in COD and COC in place of the number of levels.
    pub field: u8,
    /// The first split of each level, from the highest resolution level.
    pub levels: Vec<SyntheticBand>,
    /// Components for which the same field stands for other levels.
    pub components: Vec<(usize, Vec<SyntheticBand>)>,
}

/// A whole-sample symmetric kernel of ISO/IEC 15444-2 Annex G.
#[derive(Debug, Clone, PartialEq)]
pub struct SyntheticKernel {
    /// The value that names it in COD and COC.
    pub index: u8,
    /// Whether the last step changes the samples at odd coordinates (m_init).
    pub starts_odd: bool,
    /// The factor K of an irreversible kernel, or `None` for a reversible one.
    pub scale: Option<f64>,
    /// From step 0.
    pub steps: Vec<SyntheticStep>,
}

/// Tests give no kernel a number that is not one.
impl Eq for SyntheticKernel {}

/// One lifting step, whose offset and exponent only a reversible kernel has.
#[derive(Debug, Clone, PartialEq)]
pub struct SyntheticStep {
    pub coefficients: Vec<f64>,
    pub offset: f64,
    pub exponent: u8,
}

/// The number formats of an ATK marker segment (Table A.28).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntheticNumbers {
    I8,
    I16,
    F32,
    F64,
    F128,
}

impl SyntheticNumbers {
    pub fn push(self, value: f64, out: &mut Vec<u8>) {
        match self {
            Self::I8 => out.extend((value as i8).to_be_bytes()),
            Self::I16 => out.extend((value as i16).to_be_bytes()),
            Self::F32 => out.extend((value as f32).to_be_bytes()),
            Self::F64 => out.extend(value.to_be_bytes()),
            // The same fraction, with the exponent's bias changed.
            Self::F128 => {
                let bits = u128::from(value.to_bits());
                let exponent = bits >> 52 & 0x7ff;
                assert!(value == 0.0 || (1..0x7ff).contains(&exponent));
                let magnitude = match exponent {
                    0 => 0,
                    _ => (exponent + 16_383 - 1_023) << 112 | (bits & ((1 << 52) - 1)) << 60,
                };
                out.extend(((bits >> 63) << 127 | magnitude).to_be_bytes());
            }
        }
    }
}

impl SyntheticKernel {
    /// The ATK marker segment that defines the kernel, by marker code.
    pub fn segment(&self, numbers: SyntheticNumbers) -> (u16, Vec<u8>) {
        let reversible = self.scale.is_none();
        // Whole-sample symmetric filters, which extend signals symmetrically.
        let high = 0x48
            | u8::from(reversible) << 4
            | u8::from(self.starts_odd) << 5
            | match numbers {
                SyntheticNumbers::I8 => 0,
                SyntheticNumbers::I16 => 1,
                SyntheticNumbers::F32 => 2,
                SyntheticNumbers::F64 => 3,
                SyntheticNumbers::F128 => 4,
            };
        let mut payload = vec![high, self.index];
        if let Some(scale) = self.scale {
            numbers.push(scale, &mut payload);
        }
        payload.push(self.steps.len() as u8);
        for step in &self.steps {
            if reversible {
                payload.push(step.exponent);
                numbers.push(step.offset, &mut payload);
            }
            payload.push(step.coefficients.len() as u8);
            for coefficient in &step.coefficients {
                numbers.push(*coefficient, &mut payload);
            }
        }
        (0xff79, payload)
    }

    /// Add what each step gives, from step 0, to the samples of `signal`,
    /// which starts at coordinate `i0`, and return its samples at even and at
    /// odd coordinates (G.3). `round` rounds what a step adds.
    fn analyse(&self, signal: &[f64], i0: i64, round: impl Fn(f64) -> f64) -> (Vec<f64>, Vec<f64>) {
        let length = signal.len();
        match length {
            0 => return (Vec::new(), Vec::new()),
            1 if i0.rem_euclid(2) == 0 => return (vec![signal[0]], Vec::new()),
            1 => return (Vec::new(), vec![2.0 * signal[0]]),
            _ => {}
        }
        let mut signal = signal.to_vec();
        let last = self.steps.len() as i64 - 1;
        for (s, step) in (0..).zip(&self.steps) {
            let parity = (i64::from(self.starts_odd) + last - s) % 2;
            let before = signal.clone();
            let at = |i: i64| before[extension_index(i, i0, length)];
            for i in (i0..i0 + length as i64).filter(|i| i.rem_euclid(2) == parity) {
                let sum = (1..)
                    .step_by(2)
                    .zip(&step.coefficients)
                    .fold(step.offset, |sum, (away, coefficient)| {
                        sum + coefficient * (at(i - away) + at(i + away))
                    });
                signal[(i - i0) as usize] += round(sum / 2_f64.powi(step.exponent.into()));
            }
        }
        let (mut low, mut high) = deinterleave(&signal, i0, i0, length);
        let scale = self.scale.unwrap_or(1.0);
        low.iter_mut().for_each(|sample| *sample /= scale);
        high.iter_mut().for_each(|sample| *sample *= scale);
        (low, high)
    }

    pub fn analyse_real(&self, signal: &[f64], i0: i64) -> (Vec<f64>, Vec<f64>) {
        assert!(self.scale.is_some());
        self.analyse(signal, i0, |sum| sum)
    }

    pub fn analyse_integer(&self, signal: &[i32], i0: i64) -> (Vec<i32>, Vec<i32>) {
        assert!(self.scale.is_none());
        let signal: Vec<f64> = signal.iter().map(|sample| f64::from(*sample)).collect();
        let (low, high) = self.analyse(&signal, i0, f64::floor);
        let narrow = |band: Vec<f64>| -> Vec<i32> {
            band.into_iter()
                .map(|sample| {
                    assert!(sample.abs() < 2_f64.powi(31), "coefficient fits i32");
                    sample as i32
                })
                .collect()
        };
        (narrow(low), narrow(high))
    }
}

/// The visual masking of ISO/IEC 15444-2 Annex E for the tile-components that
/// `tile` and `component` name, or for all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntheticMasking {
    pub tile: Option<u16>,
    pub component: Option<usize>,
    pub minimum_level: u8,
    pub respect_block_boundaries: bool,
    pub window_width: u8,
    pub bits_retained: u8,
    /// In parts of 128, as `beta` is.
    pub alpha: u8,
    pub beta: u8,
}

impl SyntheticMasking {
    /// The VMS segment.
    pub fn segment(&self) -> part2_fixture::Segment {
        let component = self.component.map_or(0xffff, |index| index as u16);
        let mut payload = component.to_be_bytes().to_vec();
        payload.extend([
            self.minimum_level | u8::from(self.respect_block_boundaries) << 7,
            self.window_width,
            self.bits_retained,
            self.alpha,
            self.beta,
        ]);
        (part2_fixture::VMS, payload)
    }

    /// The indices of `band` in steps of `delta`, whose deadzone adjustment
    /// is `deadzone` steps: each coefficient is masked by those before it as
    /// a decoder has them (Equations E-1, E-5 and E-6).
    fn quantised(
        &self,
        band: &Band<f64>,
        (delta, deadzone): (f64, f64),
        bitplanes: u8,
        bits_per_sample: u8,
        (block_x, block_y): (u8, u8),
    ) -> Vec<i32> {
        let alpha = f64::from(self.alpha) / 128.0;
        let beta = f64::from(self.beta) / 128.0;
        let gain = f64::from(1_u32 << band.gain);
        let strength = (1000.0 / 2_f64.powi(i32::from(bits_per_sample) - 1)).powf(beta);
        let reach = i64::from(self.window_width);
        let dropped = u32::from(bitplanes.saturating_sub(self.bits_retained));
        let (width, height) = (band.rect.width() as i64, band.rect.height() as i64);
        let block = |x: i64, y: i64| {
            let (x, y) = (band.rect.x0 + x as u64, band.rect.y0 + y as u64);
            match self.respect_block_boundaries {
                true => (x >> block_x, y >> block_y),
                false => (0, 0),
            }
        };
        let mut known = vec![0.0_f64; band.data.len()];
        let mut indices = Vec::with_capacity(band.data.len());
        for y in 0..height {
            for x in 0..width {
                let at = (y * width + x) as usize;
                let (mut sum, mut count) = (0.0, 0);
                for above in (y - reach).max(0)..=y {
                    for beside in (x - reach).max(0)..(x + reach + 1).min(width) {
                        let before = above < y || beside < x;
                        if before && block(beside, above) == block(x, y) {
                            sum += known[(above * width + beside) as usize].powf(beta);
                            count += 1;
                        }
                    }
                }
                let factor = match count {
                    0 => 1.0,
                    _ => 1.0 + strength * sum / f64::from(count),
                };
                let masked = (band.data[at].abs() / gain).powf(alpha) / factor * gain;
                let index = (masked / delta + deadzone).floor().max(0.0) as i32;
                // A decoder reconstructs the middle of a step.
                let held = match index {
                    0 => 0,
                    _ => (f64::from(index) + 0.5 - deadzone).floor().max(0.0) as i64,
                };
                let held = (held >> dropped << dropped) as f64;
                known[at] = (held * delta / gain * factor).powf(1.0 / alpha);
                indices.push(if band.data[at] < 0.0 { -index } else { index });
            }
        }
        indices
    }
}

/// A QPD or QPC marker segment of ISO/IEC 15444-2 A.3.11 and A.3.12: the
/// quantisation of one precinct of a resolution level, with the fields of
/// [`SyntheticSpec`] of the same names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticPrecinctQuantiser {
    /// The tile, or `None` for the main header.
    pub tile: Option<u16>,
    /// The tile-part of `tile` whose header holds the segment.
    pub tile_part: u8,
    /// The component of a QPC, or `None` for a QPD.
    pub component: Option<usize>,
    pub level: u8,
    pub precinct: u16,
    pub quantisation: SyntheticQuantisation,
    pub guard_bits: u8,
    pub finer_steps: u8,
    pub deadzones: Vec<i16>,
    pub trellis: bool,
}

impl SyntheticPrecinctQuantiser {
    pub fn new(level: u8, precinct: u16) -> Self {
        Self {
            tile: None,
            tile_part: 0,
            component: None,
            level,
            precinct,
            quantisation: SyntheticQuantisation::Expounded,
            guard_bits: 2,
            finer_steps: 0,
            deadzones: Vec::new(),
            trellis: false,
        }
    }

    /// How specific the segment is (A.3.11 and A.3.12): one of a tile applies
    /// before one of the main header, and then QPC before QPD.
    fn rank(&self) -> (bool, bool) {
        (self.tile.is_some(), self.component.is_some())
    }
}

/// A resolved QPD or QPC: its Sqpd and SPqpd, and the sub-bands of the
/// tile-components that it serves, by tile plan and component.
struct ResolvedPrecinctQuantiser {
    payload: Vec<u8>,
    quantised: Vec<Vec<Option<(Vec<Band<i32>>, Quantisation)>>>,
}

/// Coding parameters for one synthetic codestream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticSpec {
    /// Image width and height on the reference grid.
    pub width: u32,
    pub height: u32,
    /// Image origin (XOsiz, YOsiz).
    pub image_origin: (u32, u32),
    /// Tile origin (XTOsiz, YTOsiz), at or before the image origin.
    pub tile_origin: (u32, u32),
    /// Nominal tile size (XTsiz, YTsiz); `None` selects one tile that covers
    /// the image.
    pub tile_size: Option<(u32, u32)>,
    /// Per-component (XRsiz, YRsiz); empty means unit sampling everywhere.
    pub sampling: Vec<(u8, u8)>,
    pub decomposition_levels: u8,
    /// The decomposition in place of that of Part 1. `decomposition_levels`
    /// holds its number of levels: see [`Self::decompose`].
    pub decomposition: Option<SyntheticDecomposition>,
    /// The wavelet kernel in place of those of Part 1, which `irreversible`
    /// agrees with: see [`Self::transform_with`].
    pub kernel: Option<SyntheticKernel>,
    /// Main-header DFS, ADS and ATK marker segments that coding styles name,
    /// by marker code.
    pub decomposition_segments: Vec<(u16, Vec<u8>)>,
    /// Log2 nominal code-block width and height, each 2 to 10.
    pub code_block_exponents: (u8, u8),
    /// Explicit (PPx, PPy) per resolution, lowest first; `None` selects the
    /// default maximal precincts.
    pub precincts: Option<Vec<(u8, u8)>>,
    pub layers: u16,
    pub progression: ProgressionOrder,
    /// Main-header POC volumes.
    pub pocs: Vec<SyntheticPoc>,
    pub sop: bool,
    pub eph: bool,
    pub code_block_style: u8,
    /// Use the irreversible 9-7 transform rather than the reversible 5-3.
    pub irreversible: bool,
    /// Quantisation style used with the irreversible transform.
    pub quantisation: SyntheticQuantisation,
    /// The deadzone adjustments of ISO/IEC 15444-2 Annex C beside the steps
    /// of the irreversible transform, in parts of 2^15 of a step: none for a
    /// Part 1 quantiser, one for every sub-band, or one for each.
    pub deadzones: Vec<i16>,
    /// Quantise the irreversible transform with the trellis of ISO/IEC
    /// 15444-2 Annex D, without deadzone adjustments.
    pub trellis: bool,
    /// How many times to halve each step of the irreversible transform. The
    /// reversible one takes as many more bit-planes.
    pub finer_steps: u8,
    /// The visual masking of the irreversible coefficients before their
    /// scalar quantisation: the first entry for a tile-component applies. The
    /// caller adds the VMS segments.
    pub visual_masking: Vec<SyntheticMasking>,
    /// Main-header and tile-part QPD and QPC marker segments.
    pub precinct_quantisers: Vec<SyntheticPrecinctQuantiser>,
    /// Write the SOT of precinct-dependent quantisation without any.
    pub extended_sot: bool,
    /// SXcod: end the COD marker segment with it.
    pub bypass_start: Option<u8>,
    /// Apply the component transform that matches the wavelet: the
    /// reversible transform with 5-3 and the irreversible one with 9-7.
    pub component_transform: bool,
    /// Emit one main-header QCC per component with component-specific
    /// steps. Otherwise one QCD carries steps for every component.
    pub component_qcc: bool,
    /// Emit one main-header COC per component repeating the COD style.
    pub redundant_coc: bool,
    /// Per-component coding: each entry emits one main-header COC and one
    /// main-header QCC for its component. The decomposition levels,
    /// code-block size and style, transform, precincts, quantisation style
    /// and guard bits of the entry's spec then apply to that component.
    pub component_coding: Vec<(usize, SyntheticSpec)>,
    /// Maxshift region-of-interest scaling.
    pub rois: Vec<SyntheticRoi>,
    /// Minimum guard bits; the irreversible path raises it when the
    /// quantised magnitudes need more.
    pub guard_bits: u8,
    /// Tile-header overrides, at most one per tile.
    pub tile_overrides: Vec<SyntheticTileOverride>,
    /// Tile-parts per tile without tile POC segments: each tile's packets are
    /// split into this many contiguous tile-parts.
    pub tile_parts: u8,
    pub tile_part_order: SyntheticTilePartOrder,
    /// Write TNsot as zero rather than the number of tile-parts.
    pub unspecified_tile_part_counts: bool,
    pub packet_headers: SyntheticPacketHeaders,
    /// Most Ippm or Ippt bytes in one PPM or PPT segment. Segments end at
    /// packet-header boundaries.
    pub packed_segment_limit: usize,
    /// Carry every PPT packet header of a tile in its first tile-part
    /// header, ahead of the tile-parts that hold the packet bodies (A.7.5).
    pub ppt_in_first_tile_part: bool,
    /// End a PPM segment after the Nppm of each tile-part that has no
    /// packets, so the next segment starts with the following Nppm (A.7.4).
    pub split_ppm_after_empty_tile_parts: bool,
    /// Emit a main-header TLM segment with 16-bit tile indices and 32-bit
    /// tile-part lengths (A.7.1).
    pub tlm: bool,
    pub packet_lengths: SyntheticPacketLengths,
    /// Ccap^15 bits 15 and 14 of an HTJ2K codestream: 0 for HTONLY, 0x8000
    /// for HTDECLARED and 0xc000 for MIXED.
    pub part15_population: u16,
    /// In a tile-component whose style sets bits 6 and 7, code every other
    /// code-block classic: odd serials are classic, and every second classic
    /// code-block spread over layers carries no bytes in its first layer.
    /// HT code-blocks then carry the clause A.4 signature, and those that
    /// start after the first layer and skip a bit-plane announce one
    /// zero-length placeholder set in the layer before. Without it every
    /// code-block of such a tile-component is HT.
    pub mixed_classic_blocks: bool,
    /// With `mixed_classic_blocks`, the classic code-block of this serial
    /// carries no bytes in any layer that includes it, so none of its
    /// contributions decides its coding method (ISO/IEC 15444-15 clause
    /// B.3). The serial must name a classic code-block that codes passes.
    pub undecided_mixed_block: Option<usize>,
    /// Replace the coefficients in the bottom-right corner of every
    /// reversible sub-band, an eighth of its width and height, by this value,
    /// however little the image's precision admits it.
    pub oversized_band_corners: Option<i32>,
}

impl SyntheticSpec {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            image_origin: (0, 0),
            tile_origin: (0, 0),
            tile_size: None,
            sampling: Vec::new(),
            decomposition_levels: 2,
            decomposition: None,
            kernel: None,
            decomposition_segments: Vec::new(),
            code_block_exponents: (4, 4),
            precincts: None,
            layers: 1,
            progression: ProgressionOrder::Lrcp,
            pocs: Vec::new(),
            sop: false,
            eph: false,
            code_block_style: 0,
            irreversible: false,
            quantisation: SyntheticQuantisation::Expounded,
            deadzones: Vec::new(),
            trellis: false,
            finer_steps: 0,
            visual_masking: Vec::new(),
            precinct_quantisers: Vec::new(),
            extended_sot: false,
            bypass_start: None,
            component_transform: false,
            component_qcc: false,
            redundant_coc: false,
            component_coding: Vec::new(),
            rois: Vec::new(),
            guard_bits: 2,
            tile_overrides: Vec::new(),
            tile_parts: 1,
            tile_part_order: SyntheticTilePartOrder::TileMajor,
            unspecified_tile_part_counts: false,
            packet_headers: SyntheticPacketHeaders::InBitStream,
            packed_segment_limit: 65_532,
            ppt_in_first_tile_part: false,
            split_ppm_after_empty_tile_parts: false,
            tlm: false,
            packet_lengths: SyntheticPacketLengths::None,
            part15_population: 0,
            mixed_classic_blocks: false,
            undecided_mixed_block: None,
            oversized_band_corners: None,
        }
    }

    fn precinct_exponents(&self, resolution: u8) -> (u8, u8) {
        self.precincts
            .as_ref()
            .map_or((15, 15), |list| list[usize::from(resolution)])
    }

    /// Select an arbitrary decomposition with these `levels`, for which
    /// `field` stands in the coding style.
    pub fn decompose(&mut self, field: u8, levels: Vec<SyntheticBand>) {
        self.decomposition_levels = levels.len() as u8;
        self.decomposition = Some(SyntheticDecomposition {
            field,
            levels,
            components: Vec::new(),
        });
    }

    /// Select a wavelet kernel, which some ATK marker segment has to define.
    pub fn transform_with(&mut self, kernel: &SyntheticKernel) {
        self.irreversible = kernel.scale.is_some();
        self.kernel = Some(kernel.clone());
    }

    fn analyse_real(&self, signal: &[f64], i0: i64) -> (Vec<f64>, Vec<f64>) {
        match &self.kernel {
            Some(kernel) => kernel.analyse_real(signal, i0),
            None => analyse_9_7(signal, i0),
        }
    }

    fn analyse_integer(&self, signal: &[i32], i0: i64) -> (Vec<i32>, Vec<i32>) {
        match &self.kernel {
            Some(kernel) => kernel.analyse_integer(signal, i0),
            None => analyse_5_3(signal, i0),
        }
    }

    /// The precinct exponents in a sub-band of `resolution` that `depths`
    /// splits across and down separate from it.
    fn band_precinct_exponents(&self, resolution: u8, depths: (u8, u8)) -> (u8, u8) {
        let (ppx, ppy) = self.precinct_exponents(resolution);
        (ppx - depths.0, ppy - depths.1)
    }

    /// The code-block exponents in such a sub-band, which its precincts limit
    /// (B-17 and B-18).
    fn block_exponents(&self, resolution: u8, depths: (u8, u8)) -> (u8, u8) {
        let (ppx, ppy) = self.band_precinct_exponents(resolution, depths);
        (
            self.code_block_exponents.0.min(ppx),
            self.code_block_exponents.1.min(ppy),
        )
    }

    /// The splits across and down between the tile-component and
    /// `resolution`.
    fn reduction(&self, resolution: u8) -> (u32, u32) {
        let levels = self.decomposition_levels - resolution;
        let Some(decomposition) = &self.decomposition else {
            return (levels.into(), levels.into());
        };
        let splits = &decomposition.levels[..usize::from(levels)];
        let count = |across: bool| {
            splits
                .iter()
                .map(SyntheticBand::directions)
                .filter(|(x, y)| if across { *x } else { *y })
                .count() as u32
        };
        (count(true), count(false))
    }

    /// Apply the COC-level fields of `coding`, with the quantisation style
    /// and guard bits its QCC carries.
    fn apply_component_coding(&mut self, coding: &SyntheticSpec) {
        self.decomposition_levels = coding.decomposition_levels;
        self.decomposition = coding.decomposition.clone();
        self.code_block_exponents = coding.code_block_exponents;
        self.code_block_style = coding.code_block_style;
        self.irreversible = coding.irreversible;
        self.kernel = coding.kernel.clone();
        self.precincts = coding.precincts.clone();
        self.quantisation = coding.quantisation;
        self.deadzones = coding.deadzones.clone();
        self.trellis = coding.trellis;
        self.guard_bits = coding.guard_bits;
    }

    /// The main-header coding of one component: COD, then its COC.
    fn main_component_spec(&self, component: usize) -> Self {
        let mut spec = self.clone();
        if let Some((_, coding)) = self
            .component_coding
            .iter()
            .find(|(index, _)| *index == component)
        {
            spec.apply_component_coding(coding);
        }
        spec
    }

    /// The Maxshift value of one tile-component: a tile RGN, then a main RGN.
    fn roi_shift(&self, tile: u16, component: usize) -> Option<u8> {
        let find = |scope: Option<u16>| {
            self.rois
                .iter()
                .find(|roi| roi.tile == scope && roi.component == component)
                .map(|roi| roi.shift)
        };
        find(Some(tile)).or_else(|| find(None))
    }

    fn separation(&self, component: usize) -> (u64, u64) {
        let (x, y) = self.sampling.get(component).copied().unwrap_or((1, 1));
        (u64::from(x), u64::from(y))
    }

    fn reference_rect(&self) -> Rect {
        let (x0, y0) = (
            u64::from(self.image_origin.0),
            u64::from(self.image_origin.1),
        );
        Rect {
            x0,
            y0,
            x1: x0 + u64::from(self.width),
            y1: y0 + u64::from(self.height),
        }
    }

    /// Absolute component bounds (B-12) over this spec's image. For a tile
    /// plan, whose image is its tile, these are the tile-component bounds.
    fn component_rect(&self, component: usize) -> Rect {
        let image = self.reference_rect();
        let (separation_x, separation_y) = self.separation(component);
        Rect {
            x0: image.x0.div_ceil(separation_x),
            y0: image.y0.div_ceil(separation_y),
            x1: image.x1.div_ceil(separation_x),
            y1: image.y1.div_ceil(separation_y),
        }
    }

    /// Width and height of one image-component's sample array.
    pub fn component_dimensions(&self, component: usize) -> (u32, u32) {
        let rect = self.component_rect(component);
        (rect.width() as u32, rect.height() as u32)
    }

    fn resolution_rect(&self, component: usize, resolution: u8) -> Rect {
        let (across, down) = self.reduction(resolution);
        let rect = self.component_rect(component);
        Rect {
            x0: rect.x0.div_ceil(1 << across),
            y0: rect.y0.div_ceil(1 << down),
            x1: rect.x1.div_ceil(1 << across),
            y1: rect.y1.div_ceil(1 << down),
        }
    }

    /// Number of tiles in the grid (B.3, equation B-5).
    pub fn tile_grid_count(&self) -> usize {
        let image = self.reference_rect();
        let (width, height) = self.nominal_tile_size();
        let across = (image.x1 - u64::from(self.tile_origin.0)).div_ceil(width);
        let down = (image.y1 - u64::from(self.tile_origin.1)).div_ceil(height);
        usize::try_from(across * down).expect("tile count fits usize")
    }

    /// Nominal tile size after defaulting to one tile.
    fn nominal_tile_size(&self) -> (u64, u64) {
        let image = self.reference_rect();
        self.tile_size.map_or(
            (
                image.x1 - u64::from(self.tile_origin.0),
                image.y1 - u64::from(self.tile_origin.1),
            ),
            |(width, height)| (u64::from(width), u64::from(height)),
        )
    }
}

/// Half-open absolute rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x0: u64,
    y0: u64,
    x1: u64,
    y1: u64,
}

impl Rect {
    fn width(self) -> u64 {
        self.x1 - self.x0
    }

    fn height(self) -> u64 {
        self.y1 - self.y0
    }

    fn intersect(self, other: Self) -> Self {
        let x0 = self.x0.max(other.x0);
        let y0 = self.y0.max(other.y0);
        Self {
            x0,
            y0,
            x1: self.x1.min(other.x1).max(x0),
            y1: self.y1.min(other.y1).max(y0),
        }
    }

    fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
}

/// Deterministic pseudo-random component samples spanning the full range.
pub fn synthetic_component(
    bits_per_sample: u8,
    signed: bool,
    width: u32,
    height: u32,
    seed: u32,
) -> SyntheticComponent {
    let count = width as usize * height as usize;
    let mut state = seed.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
    let range = 1_i64 << bits_per_sample;
    let low = if signed { -(range / 2) } else { 0 };
    let mut samples = Vec::with_capacity(count);
    for index in 0..count {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        // Mix a smooth ramp with noise so sub-bands carry varied magnitudes.
        let x = (index % width as usize) as i64;
        let y = (index / width as usize) as i64;
        let ramp = (x * 7 + y * 3) * range / (i64::from(width) * 7 + i64::from(height) * 3 + 1);
        let noise = i64::from(state % 64) * range / 256;
        let value = (ramp + noise).rem_euclid(range) + low;
        samples.push(value);
    }
    SyntheticComponent {
        bits_per_sample,
        signed,
        samples,
    }
}

/// Deterministic samples of a `bits_per_sample` component that span only
/// `span_bits` bits centred on the DC level-shift point, so that wide
/// components can be coded within the classic 30 magnitude bit-planes.
pub fn synthetic_component_around_centre(
    bits_per_sample: u8,
    signed: bool,
    span_bits: u8,
    width: u32,
    height: u32,
    seed: u32,
) -> SyntheticComponent {
    assert!(span_bits <= bits_per_sample);
    let centre = if signed {
        0
    } else {
        1_i64 << (bits_per_sample - 1)
    };
    let mut component = synthetic_component(span_bits, true, width, height, seed);
    for sample in &mut component.samples {
        *sample += centre;
    }
    component.bits_per_sample = bits_per_sample;
    component.signed = signed;
    component
}

/// One tile's geometry and effective coding.
struct TilePlan {
    index: u16,
    /// Effective coding spec whose image is this tile: its geometry fields
    /// give the tile's area on the reference grid (B-7 to B-10).
    spec: SyntheticSpec,
    /// `spec` with each component's COC applied (A.6.2 precedence).
    components: Vec<SyntheticSpec>,
    /// The tile's entry in `tile_overrides`, if any.
    tile_override: Option<usize>,
    /// Number of volumes in each tile POC segment.
    poc_segments: Vec<usize>,
}

/// Tiles in raster order with their effective coding (A.6 precedence).
fn tile_plans(spec: &SyntheticSpec, component_count: usize) -> Vec<TilePlan> {
    let image = spec.reference_rect();
    let (origin_x, origin_y) = (u64::from(spec.tile_origin.0), u64::from(spec.tile_origin.1));
    let (tile_width, tile_height) = spec.nominal_tile_size();
    let columns = (image.x1 - origin_x).div_ceil(tile_width);
    let rows = (image.y1 - origin_y).div_ceil(tile_height);
    let mut plans = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let index = (row * columns + column) as u16;
            let rect = image.intersect(Rect {
                x0: origin_x + column * tile_width,
                y0: origin_y + row * tile_height,
                x1: origin_x + (column + 1) * tile_width,
                y1: origin_y + (row + 1) * tile_height,
            });
            assert!(!rect.is_empty(), "every tile intersects the image");
            let tile_override = spec
                .tile_overrides
                .iter()
                .position(|entry| entry.tile == index);
            let mut tile = spec.clone();
            tile.tile_overrides = Vec::new();
            let mut poc_segments = Vec::new();
            if let Some(entry) = tile_override.map(|position| &spec.tile_overrides[position]) {
                let coding = &entry.coding;
                if entry.cod || entry.coc {
                    tile.decomposition_levels = coding.decomposition_levels;
                    tile.decomposition = coding.decomposition.clone();
                    tile.code_block_exponents = coding.code_block_exponents;
                    tile.code_block_style = coding.code_block_style;
                    tile.irreversible = coding.irreversible;
                    tile.kernel = coding.kernel.clone();
                    tile.precincts = coding.precincts.clone();
                }
                if entry.cod {
                    tile.layers = coding.layers;
                    tile.progression = coding.progression;
                    tile.component_transform = coding.component_transform;
                    tile.sop = coding.sop;
                    tile.bypass_start = coding.bypass_start;
                    tile.eph = coding.eph;
                }
                if entry.qcd || entry.qcc {
                    tile.quantisation = coding.quantisation;
                    tile.deadzones = coding.deadzones.clone();
                    tile.trellis = coding.trellis;
                    tile.finer_steps = coding.finer_steps;
                    tile.guard_bits = coding.guard_bits;
                }
                if !entry.poc_segments.is_empty() {
                    tile.pocs = entry.poc_segments.concat();
                    poc_segments = entry.poc_segments.iter().map(Vec::len).collect();
                }
            }
            tile.width = rect.width() as u32;
            tile.height = rect.height() as u32;
            tile.image_origin = (rect.x0 as u32, rect.y0 as u32);
            tile.tile_origin = tile.image_origin;
            tile.tile_size = None;
            let entry = tile_override.map(|position| &spec.tile_overrides[position]);
            let components = (0..component_count)
                .map(|component| {
                    let mut coding = tile.clone();
                    let find = |list: &[(usize, SyntheticSpec)]| {
                        list.iter()
                            .find(|(index, _)| *index == component)
                            .map(|(_, coding)| coding.clone())
                    };
                    let tile_coc = entry.and_then(|entry| find(&entry.component_coding));
                    let tile_wide = entry.is_some_and(|entry| entry.cod || entry.coc);
                    if let Some(component_coding) = tile_coc {
                        coding.apply_component_coding(&component_coding);
                    } else if !tile_wide
                        && let Some(component_coding) = find(&spec.component_coding)
                    {
                        coding.apply_component_coding(&component_coding);
                    }
                    if let Some(decomposition) = &mut coding.decomposition
                        && let Some((_, levels)) = decomposition
                            .components
                            .iter()
                            .find(|(index, _)| *index == component)
                    {
                        decomposition.levels = levels.clone();
                        coding.decomposition_levels = decomposition.levels.len() as u8;
                    }
                    coding
                })
                .collect();
            plans.push(TilePlan {
                index,
                spec: tile,
                components,
                tile_override,
                poc_segments,
            });
        }
    }
    plans
}

/// The marker segment whose quantisation applies to one tile-component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum QuantisationSource {
    MainQcd,
    MainQcc(usize),
    /// Indexed by tile plan.
    TileQcd(usize),
    TileQcc(usize, usize),
}

fn quantisation_source(
    spec: &SyntheticSpec,
    plan_index: usize,
    plan: &TilePlan,
    component: usize,
) -> QuantisationSource {
    let entry = plan
        .tile_override
        .map(|position| &spec.tile_overrides[position]);
    let has_coding =
        |list: &[(usize, SyntheticSpec)]| list.iter().any(|(index, _)| *index == component);
    if entry.is_some_and(|entry| entry.qcc || has_coding(&entry.component_coding)) {
        QuantisationSource::TileQcc(plan_index, component)
    } else if entry.is_some_and(|entry| entry.qcd) {
        QuantisationSource::TileQcd(plan_index)
    } else if spec.component_qcc || has_coding(&spec.component_coding) {
        QuantisationSource::MainQcc(component)
    } else {
        QuantisationSource::MainQcd
    }
}

/// One tile-component's sub-bands before quantisation.
enum TileComponentBands {
    Reversible(Vec<Band<i32>>),
    Irreversible(Vec<Band<f64>>),
}

impl TileComponentBands {
    /// The gain of each sub-band.
    fn gains(&self) -> Vec<u8> {
        match self {
            Self::Reversible(bands) => bands.iter().map(|band| band.gain).collect(),
            Self::Irreversible(bands) => bands.iter().map(|band| band.gain).collect(),
        }
    }
}

/// One packet: its header, its body and the tile POC segment of its volume.
struct SyntheticPacket {
    header: Vec<u8>,
    body: Vec<u8>,
    segment: usize,
}

/// Encode `components`, each given over its image-component, as one Part 1
/// codestream.
pub fn encode(spec: &SyntheticSpec, components: &[SyntheticComponent]) -> Vec<u8> {
    assert!(!components.is_empty());
    assert!(spec.tile_origin.0 <= spec.image_origin.0);
    assert!(spec.tile_origin.1 <= spec.image_origin.1);
    let image_rects: Vec<Rect> = (0..components.len())
        .map(|index| spec.component_rect(index))
        .collect();
    let shifted: Vec<Vec<i32>> = components
        .iter()
        .zip(&image_rects)
        .map(|(component, rect)| {
            assert_eq!(component.samples.len() as u64, rect.width() * rect.height());
            let shift = if component.signed {
                0
            } else {
                1_i64 << (component.bits_per_sample - 1)
            };
            component
                .samples
                .iter()
                .map(|value| i32::try_from(value - shift).expect("level-shifted sample fits i32"))
                .collect()
        })
        .collect();

    let plans = tile_plans(spec, components.len());
    let bands: Vec<Vec<TileComponentBands>> = plans
        .iter()
        .map(|plan| tile_bands(plan, &shifted, &image_rects))
        .collect();

    // Resolve every quantisation marker from the tile-components it serves.
    let widest = components
        .iter()
        .map(|component| component.bits_per_sample)
        .max()
        .unwrap_or(1);
    let mut served: BTreeMap<QuantisationSource, Vec<(usize, usize)>> = BTreeMap::new();
    served.insert(QuantisationSource::MainQcd, Vec::new());
    for component in 0..components.len() {
        if spec.component_qcc
            || spec
                .component_coding
                .iter()
                .any(|(index, _)| *index == component)
        {
            served.insert(QuantisationSource::MainQcc(component), Vec::new());
        }
    }
    for (plan_index, plan) in plans.iter().enumerate() {
        for component in 0..components.len() {
            served
                .entry(quantisation_source(spec, plan_index, plan, component))
                .or_default()
                .push((plan_index, component));
        }
    }
    let mut markers = BTreeMap::new();
    let mut quantised: Vec<Vec<Option<(Vec<Band<i32>>, Quantisation)>>> = plans
        .iter()
        .map(|_| (0..components.len()).map(|_| None).collect())
        .collect();
    for (source, pairs) in &served {
        let main_component;
        let (marker_spec, precision) = match *source {
            QuantisationSource::MainQcd => (spec, widest),
            QuantisationSource::MainQcc(component) => {
                main_component = spec.main_component_spec(component);
                (&main_component, components[component].bits_per_sample)
            }
            QuantisationSource::TileQcd(plan) => (&plans[plan].spec, widest),
            QuantisationSource::TileQcc(plan, component) => (
                &plans[plan].components[component],
                components[component].bits_per_sample,
            ),
        };
        let marker = resolve_marker(
            marker_spec,
            precision,
            pairs,
            &plans,
            &bands,
            components,
            &mut quantised,
        );
        markers.insert(*source, marker);
    }
    let precinct_quantisers: Vec<ResolvedPrecinctQuantiser> = spec
        .precinct_quantisers
        .iter()
        .map(|entry| resolve_precinct_quantiser(entry, &plans, &bands, components))
        .collect();

    let mut tile_packets = Vec::new();
    let mut serial = 0_usize;
    for (plan_index, plan) in plans.iter().enumerate() {
        let tile = &plan.spec;
        let mut precincts: Vec<Vec<Vec<Precinct>>> = Vec::new();
        let mut precinct_grid: Vec<Vec<(u64, u64)>> = Vec::new();
        for (component, entry) in quantised[plan_index].iter().enumerate() {
            let (component_bands, effective) = entry.as_ref().expect("every pair is served");
            let coding = &plan.components[component];
            let roi_shift = spec.roi_shift(plan.index, component);
            let mut component_precincts = Vec::new();
            let mut component_grid = Vec::new();
            let tile_source = matches!(
                quantisation_source(spec, plan_index, plan, component),
                QuantisationSource::TileQcd(_) | QuantisationSource::TileQcc(..)
            );
            for resolution in 0..=coding.decomposition_levels {
                let quantiser = |precinct: usize| {
                    spec.precinct_quantisers
                        .iter()
                        .zip(&precinct_quantisers)
                        .filter(|(entry, _)| {
                            entry.level == resolution
                                && usize::from(entry.precinct) == precinct
                                && entry.component.is_none_or(|index| index == component)
                                && entry.tile.map_or(!tile_source, |tile| tile == plan.index)
                        })
                        .max_by_key(|(entry, _)| entry.rank())
                        .map_or((component_bands, effective), |(_, resolved)| {
                            let (bands, effective) = resolved.quantised[plan_index][component]
                                .as_ref()
                                .expect("every pair of its scope is served");
                            (bands, effective)
                        })
                };
                let (grid, list) = build_resolution(
                    coding,
                    component,
                    component_bands,
                    &quantiser,
                    roi_shift,
                    resolution,
                    &mut serial,
                );
                component_grid.push(grid);
                component_precincts.push(list);
            }
            precincts.push(component_precincts);
            precinct_grid.push(component_grid);
        }
        let segment_of_volume: Vec<usize> = plan
            .poc_segments
            .iter()
            .enumerate()
            .flat_map(|(segment, count)| core::iter::repeat_n(segment, *count))
            .collect();
        let packets: Vec<SyntheticPacket> = packet_order(tile, &plan.components, &precinct_grid)
            .into_iter()
            .map(|(layer, resolution, component, precinct, volume)| {
                let target = &mut precincts[component][usize::from(resolution)][precinct];
                let (header, body) = target.packet(layer);
                SyntheticPacket {
                    header,
                    body,
                    segment: segment_of_volume.get(volume).copied().unwrap_or(0),
                }
            })
            .collect();
        tile_packets.push(packets);
    }

    assemble(
        spec,
        components,
        &plans,
        &markers,
        &precinct_quantisers,
        tile_packets,
    )
}

/// Byte offsets of the fields of `codestream`'s leading SIZ segment that give
/// the image and tile size: Xsiz, Ysiz, XTsiz and YTsiz.
const SIZ_SIZES: [usize; 4] = [8, 12, 24, 28];

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

/// Offset of the first SOT marker of `codestream`.
fn first_tile_part(codestream: &[u8]) -> usize {
    let mut at = 2;
    while codestream[at..at + 2] != [0xff, 0x90] {
        at += 2 + usize::from(u16::from_be_bytes([codestream[at + 2], codestream[at + 3]]));
    }
    at
}

/// An image of `columns` by `rows` tiles whose tile at each column and row
/// repeats that of `cell`, a codestream of [`encode`] with a tile grid at the
/// origin, so that a large image costs no more to encode than `cell`.
///
/// Tiles are coded independently, so the image is the samples of `cell`
/// repeated over the larger grid.
pub fn repeat_tiles(cell: &[u8], columns: u32, rows: u32) -> Vec<u8> {
    let [width, height, tile_width, tile_height] = SIZ_SIZES.map(|at| be32(cell, at));
    let grid = (width.div_ceil(tile_width), height.div_ceil(tile_height));
    let mut at = first_tile_part(cell);
    let mut out = cell[..at].to_vec();
    out[SIZ_SIZES[0]..][..4].copy_from_slice(&(columns * tile_width).to_be_bytes());
    out[SIZ_SIZES[1]..][..4].copy_from_slice(&(rows * tile_height).to_be_bytes());
    let mut parts = vec![Vec::new(); (grid.0 * grid.1) as usize];
    while cell[at..at + 2] == [0xff, 0x90] {
        let length = be32(cell, at + 6) as usize;
        let tile = usize::from(u16::from_be_bytes([cell[at + 4], cell[at + 5]]));
        parts[tile].push(&cell[at..at + length]);
        at += length;
    }
    for row in 0..rows {
        for column in 0..columns {
            let index = u16::try_from(row * columns + column).expect("the tile index fits Isot");
            for part in &parts[(row % grid.1 * grid.0 + column % grid.0) as usize] {
                let start = out.len();
                out.extend_from_slice(part);
                out[start + 4..start + 6].copy_from_slice(&index.to_be_bytes());
            }
        }
    }
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}

/// One tile of `components` components of `width` by `height` samples,
/// five decomposition levels and code-blocks of 2 to the `block` width
/// and height exponents, whose packets are all empty.
pub fn empty_packet_tile(width: u32, height: u32, components: u16, block: (u8, u8)) -> Vec<u8> {
    const LEVELS: u8 = 5;
    let mut bytes = vec![0xff, 0x4f];
    let mut segment = |marker: u16, body: &[u8]| {
        bytes.extend_from_slice(&marker.to_be_bytes());
        bytes.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
        bytes.extend_from_slice(body);
    };
    let mut siz = vec![0, 0];
    for value in [width, height, 0, 0, width, height, 0, 0] {
        siz.extend_from_slice(&value.to_be_bytes());
    }
    siz.extend_from_slice(&components.to_be_bytes());
    for _ in 0..components {
        siz.extend_from_slice(&[7, 1, 1]);
    }
    segment(0xff51, &siz);
    let cod = [0, 0, 0, 1, 0, LEVELS, block.0 - 2, block.1 - 2, 0, 1];
    segment(0xff52, &cod);
    let mut qcd = vec![0x40, 8 << 3];
    for _ in 0..LEVELS {
        qcd.extend_from_slice(&[9 << 3, 9 << 3, 10 << 3]);
    }
    segment(0xff5c, &qcd);
    // One packet of one zero bit for each maximal precinct.
    let precincts = (0..=LEVELS)
        .map(|reduction| {
            let spans = |length: u32| length.div_ceil(1 << reduction).div_ceil(1 << 15);
            spans(width) * spans(height)
        })
        .sum::<u32>();
    let packets = vec![0; precincts as usize * usize::from(components)];
    let mut sot = vec![0, 0];
    sot.extend_from_slice(&(packets.len() as u32 + 14).to_be_bytes());
    sot.extend_from_slice(&[0, 1]);
    segment(0xff90, &sot);
    bytes.extend_from_slice(&[0xff, 0x93]);
    bytes.extend_from_slice(&packets);
    bytes.extend_from_slice(&[0xff, 0xd9]);
    bytes
}

/// A one-tile image `factor` times as wide and as high as `cell`, whose
/// precincts in every resolution repeat those of `cell` across and down.
///
/// `cell` is `encode(spec, _)` for `components` components in one tile and
/// one tile-part at the origin, with one layer in a resolution-major
/// progression, SOP markers, and explicit precincts that divide each
/// resolution of each component. The markers split `cell` into packets; the
/// larger image has none. The larger image is not the samples of
/// `cell` repeated, as no coefficient is computed across the seams, but its
/// coefficients repeat: two of its windows `cell`'s width or height apart
/// hold the same samples, as do windows of two such images, where the
/// synthesis of both stays inside the image.
pub fn repeat_precincts(
    cell: &[u8],
    spec: &SyntheticSpec,
    components: usize,
    factor: u32,
) -> Vec<u8> {
    let precincts = spec.precincts.as_ref().expect("explicit precincts");
    assert!(spec.sop && !spec.eph && spec.layers == 1 && spec.tile_size.is_none());
    let sot = first_tile_part(cell);
    let mut out = cell[..sot + 14].to_vec();
    for at in SIZ_SIZES {
        let size = be32(cell, at) * factor;
        out[at..at + 4].copy_from_slice(&size.to_be_bytes());
    }
    let cod = out
        .windows(2)
        .position(|marker| marker == [0xff, 0x52])
        .expect("the main header holds COD");
    out[cod + 4] &= !0x02;
    // No packet header or body holds a marker, so SOP splits the packets.
    let body = &cell[sot + 14..cell.len() - 2];
    let starts: Vec<usize> = body
        .windows(2)
        .enumerate()
        .filter_map(|(at, pair)| (pair == [0xff, 0x91]).then_some(at))
        .chain([body.len()])
        .collect();
    let mut packets = starts.windows(2).map(|pair| &body[pair[0]..pair[1]]);
    for resolution in 0..=spec.decomposition_levels {
        let discarded = spec.decomposition_levels - resolution;
        let (exponent_x, exponent_y) = precincts[usize::from(resolution)];
        for component in 0..components {
            let (width, height) = spec.component_dimensions(component);
            let count = |size: u32, exponent: u8| {
                let size = size >> discarded;
                assert_eq!(size % (1 << exponent), 0, "precincts divide a resolution");
                (size >> exponent) as usize
            };
            let (across, down) = (count(width, exponent_x), count(height, exponent_y));
            let grid: Vec<&[u8]> = packets.by_ref().take(across * down).collect();
            for row in 0..down * factor as usize {
                for column in 0..across * factor as usize {
                    // SOP takes six bytes before the packet (A.8.1).
                    out.extend_from_slice(&grid[row % down * across + column % across][6..]);
                }
            }
        }
    }
    assert!(packets.next().is_none(), "every packet is placed");
    let length = u32::try_from(out.len() - sot).expect("the tile-part fits Psot");
    out[sot + 6..sot + 10].copy_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}

/// The image-components a decode of `encode(spec, components)` returns with
/// `discard_levels` resolution levels discarded, as level-shifted sample
/// values before clamping, one raster plane per component over its reduced
/// image-component (B-14).
///
/// Each tile-component contributes the LL band left by `discard_levels`
/// levels of the forward transform (F.4), placed at its reduced bounds. With
/// `before_component_transform`, a tile's forward component transform is
/// applied first, so components 0 to 2 are the codestream components the
/// inverse transform would take as input (G.1); otherwise every component is
/// transformed on its own. The 5-3 transform is lossless, so a decode of a
/// 5-3 component must equal its plane exactly when the codestream is not
/// truncated; a 9-7 plane is unquantised and unrounded.
pub fn reduced_reference(
    spec: &SyntheticSpec,
    components: &[SyntheticComponent],
    discard_levels: u8,
    before_component_transform: bool,
) -> Vec<Vec<f64>> {
    let image_rects: Vec<Rect> = (0..components.len())
        .map(|index| spec.component_rect(index))
        .collect();
    let shifted: Vec<Vec<i32>> = components
        .iter()
        .zip(&image_rects)
        .map(|(component, rect)| {
            assert_eq!(component.samples.len() as u64, rect.width() * rect.height());
            let shift = if component.signed {
                0
            } else {
                1_i64 << (component.bits_per_sample - 1)
            };
            component
                .samples
                .iter()
                .map(|value| i32::try_from(value - shift).expect("level-shifted sample fits i32"))
                .collect()
        })
        .collect();
    let scale = 1_u64 << discard_levels;
    let reduce = |rect: Rect| Rect {
        x0: rect.x0.div_ceil(scale),
        y0: rect.y0.div_ceil(scale),
        x1: rect.x1.div_ceil(scale),
        y1: rect.y1.div_ceil(scale),
    };
    let mut outputs: Vec<Vec<f64>> = image_rects
        .iter()
        .map(|rect| vec![0.0; (reduce(*rect).width() * reduce(*rect).height()) as usize])
        .collect();
    for plan in tile_plans(spec, components.len()) {
        let tile = &plan.spec;
        let rects: Vec<Rect> = (0..shifted.len())
            .map(|component| tile.component_rect(component))
            .collect();
        let mut planes: Vec<Vec<i32>> = shifted
            .iter()
            .zip(&image_rects)
            .zip(&rects)
            .map(|((plane, image), rect)| {
                let stride = image.width() as usize;
                let mut samples = Vec::new();
                for y in rect.y0..rect.y1 {
                    let start = (y - image.y0) as usize * stride + (rect.x0 - image.x0) as usize;
                    samples.extend_from_slice(&plane[start..start + rect.width() as usize]);
                }
                samples
            })
            .collect();
        let mut real: Vec<Vec<f64>> = planes
            .iter()
            .map(|plane| plane.iter().map(|value| f64::from(*value)).collect())
            .collect();
        if before_component_transform && tile.component_transform {
            if plan.components[0].irreversible {
                forward_irreversible_component_transform(&mut real);
            } else {
                forward_reversible_component_transform(&mut planes);
            }
        }
        for (component, coding) in plan.components.iter().enumerate() {
            assert!(discard_levels <= coding.decomposition_levels);
            let rect = rects[component];
            let low = if coding.irreversible {
                let analyse = |signal: &[f64], i0| coding.analyse_real(signal, i0);
                forward_dwt(&real[component], rect, discard_levels, &analyse).remove(0)
            } else {
                let analyse = |signal: &[i32], i0| coding.analyse_integer(signal, i0);
                let band =
                    forward_dwt(&planes[component], rect, discard_levels, &analyse).remove(0);
                band.map(|value| f64::from(*value))
            };
            assert_eq!(low.rect, reduce(rect));
            let plane_rect = reduce(image_rects[component]);
            let stride = plane_rect.width() as usize;
            let width = low.rect.width() as usize;
            for (row, y) in (low.rect.y0..low.rect.y1).enumerate() {
                let start =
                    (y - plane_rect.y0) as usize * stride + (low.rect.x0 - plane_rect.x0) as usize;
                outputs[component][start..start + width]
                    .copy_from_slice(&low.data[row * width..(row + 1) * width]);
            }
        }
    }
    outputs
}

/// Level-shifted samples of one tile, through the tile's component transform
/// and each component's forward wavelet transform.
fn tile_bands(
    plan: &TilePlan,
    shifted: &[Vec<i32>],
    image_rects: &[Rect],
) -> Vec<TileComponentBands> {
    let tile = &plan.spec;
    let rects: Vec<Rect> = (0..shifted.len())
        .map(|component| tile.component_rect(component))
        .collect();
    let mut planes: Vec<Vec<i32>> = shifted
        .iter()
        .zip(image_rects)
        .zip(&rects)
        .map(|((plane, image), rect)| {
            let stride = image.width() as usize;
            let mut samples = Vec::new();
            for y in rect.y0..rect.y1 {
                let start = (y - image.y0) as usize * stride + (rect.x0 - image.x0) as usize;
                samples.extend_from_slice(&plane[start..start + rect.width() as usize]);
            }
            samples
        })
        .collect();
    let mut real: Vec<Vec<f64>> = planes
        .iter()
        .map(|plane| plane.iter().map(|value| f64::from(*value)).collect())
        .collect();
    if tile.component_transform {
        assert!(planes.len() >= 3);
        assert!(rects[0] == rects[1] && rects[0] == rects[2]);
        let irreversible = plan.components[0].irreversible;
        assert!(
            plan.components[1].irreversible == irreversible
                && plan.components[2].irreversible == irreversible,
            "components 0 to 2 share one wavelet transform under a component transform"
        );
        if irreversible {
            forward_irreversible_component_transform(&mut real);
        } else {
            forward_reversible_component_transform(&mut planes);
        }
    }
    planes
        .iter()
        .zip(&real)
        .zip(&rects)
        .zip(&plan.components)
        .map(|(((plane, real), rect), coding)| {
            if coding.irreversible {
                let analyse = |signal: &[f64], i0| coding.analyse_real(signal, i0);
                TileComponentBands::Irreversible(coding.forward(real, *rect, &analyse))
            } else {
                let analyse = |signal: &[i32], i0| coding.analyse_integer(signal, i0);
                let mut bands = coding.forward(plane, *rect, &analyse);
                if let Some(value) = tile.oversized_band_corners {
                    for band in &mut bands {
                        let (width, height) = (band.rect.width(), band.rect.height());
                        for (index, coefficient) in (0_u64..).zip(&mut band.data) {
                            if index % width * 8 >= width * 7 && index / width * 8 >= height * 7 {
                                *coefficient = value;
                            }
                        }
                    }
                }
                TileComponentBands::Reversible(bands)
            }
        })
        .collect()
}

/// G.2 forward reversible component transform on components 0 to 2.
fn forward_reversible_component_transform(planes: &mut [Vec<i32>]) {
    let [first, second, third, ..] = planes else {
        unreachable!("three components were asserted");
    };
    for ((red, green), blue) in first
        .iter_mut()
        .zip(second.iter_mut())
        .zip(third.iter_mut())
    {
        let (r, g, b) = (i64::from(*red), i64::from(*green), i64::from(*blue));
        let narrow = |value: i64| i32::try_from(value).expect("RCT output fits i32");
        *red = narrow((r + 2 * g + b) >> 2);
        *green = narrow(b - g);
        *blue = narrow(r - g);
    }
}

/// Forward irreversible component transform as the inverse of the decoder
/// matrix of equations G-12 to G-14.
fn forward_irreversible_component_transform(planes: &mut [Vec<f64>]) {
    // Rows give (R, G, B) from (Y, Cb, Cr).
    let decoder = [
        [1.0, 0.0, 1.402],
        [1.0, -0.344_13, -0.714_14],
        [1.0, 1.772, 0.0],
    ];
    let encoder = invert_3x3(decoder);
    let [first, second, third, ..] = planes else {
        unreachable!("three components were asserted");
    };
    for ((red, green), blue) in first
        .iter_mut()
        .zip(second.iter_mut())
        .zip(third.iter_mut())
    {
        let rgb = [*red, *green, *blue];
        let row = |index: usize| -> f64 {
            encoder[index]
                .iter()
                .zip(rgb)
                .map(|(weight, value)| weight * value)
                .sum()
        };
        (*red, *green, *blue) = (row(0), row(1), row(2));
    }
}

fn invert_3x3(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let cofactor = |row: usize, column: usize| -> f64 {
        let (r0, r1) = ((row + 1) % 3, (row + 2) % 3);
        let (c0, c1) = ((column + 1) % 3, (column + 2) % 3);
        m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]
    };
    let determinant: f64 = (0..3)
        .map(|column| m[0][column] * cofactor(0, column))
        .sum();
    let mut inverse = [[0.0; 3]; 3];
    for (row, values) in inverse.iter_mut().enumerate() {
        for (column, value) in values.iter_mut().enumerate() {
            *value = cofactor(column, row) / determinant;
        }
    }
    inverse
}

/// Quantisation parameters carried by one QCD or QCC.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Quantisation {
    guard_bits: u8,
    /// Sqcd style: 0 none, 1 scalar derived, 2 scalar expounded.
    style: u8,
    /// (exponent, mantissa) per sub-band in QCD order.
    steps: Vec<(u8, u16)>,
    /// num_nz of ISO/IEC 15444-2 Annex C: none, one, or one per sub-band.
    deadzones: Vec<i16>,
    /// The indices are trellis coded (ISO/IEC 15444-2 Annex D).
    trellis: bool,
}

impl Quantisation {
    /// The steps that apply to a tile-component with `count` sub-bands. A
    /// derived declaration expands by equation E-5 relative to its LL step,
    /// so its exponent falls by one for each level fewer between a sub-band
    /// and the tile-component: `levels` lists those of each sub-band.
    fn effective(&self, levels: &[u8]) -> Self {
        let count = levels.len();
        let steps = if self.style == 1 {
            let (exponent, mantissa) = self.steps[0];
            levels
                .iter()
                .map(|level| (exponent + level - levels[0], mantissa))
                .collect()
        } else {
            assert!(
                self.steps.len() >= count,
                "quantisation covers every sub-band"
            );
            self.steps[..count].to_vec()
        };
        Self {
            guard_bits: self.guard_bits,
            style: self.style,
            steps,
            deadzones: self.deadzones.clone(),
            trellis: self.trellis,
        }
    }
}

/// How many fractional bits of the nominal range each 9-7 step resolves.
const FINE_STEP_BITS: u8 = 2;

fn subband_gain(kind: u8) -> u8 {
    match kind {
        0 => 0,
        1 | 2 => 1,
        _ => 2,
    }
}

/// Steps for `count` sub-bands of one QCD or QCC whose components have at
/// most `precision` bits. Equation E-3 then gives each step as at most
/// 2^-2 (1 + mantissa / 2^11) in coefficient units, so the largest step is
/// just under 0.5. The sub-bands have the gains `gains`.
fn irreversible_steps(spec: &SyntheticSpec, gains: &[u8], precision: u8) -> Vec<(u8, u16)> {
    let levels = spec.decomposition_levels;
    match spec.quantisation {
        SyntheticQuantisation::Expounded => gains
            .iter()
            .enumerate()
            .map(|(index, gain)| {
                // The five-bit exponent caps how fine a wide component's
                // steps can be.
                let exponent = (precision + gain + FINE_STEP_BITS + spec.finer_steps).min(31);
                (exponent, ((index * 397 + 211) % 2048) as u16)
            })
            .collect(),
        SyntheticQuantisation::Derived => {
            // E-5: exponent_b = exponent_0 - NL + n_b. The finest level has
            // n_b = 1 and the largest gain, two.
            let base = (precision + levels + 1 + FINE_STEP_BITS + spec.finer_steps).min(31);
            vec![(base, 0x2a5); gains.len()]
        }
    }
}

/// Resolve one quantisation marker from the tile-components it serves and
/// record their quantised sub-bands and effective quantisation.
fn resolve_marker(
    marker_spec: &SyntheticSpec,
    precision: u8,
    pairs: &[(usize, usize)],
    plans: &[TilePlan],
    bands: &[Vec<TileComponentBands>],
    components: &[SyntheticComponent],
    quantised: &mut [Vec<Option<(Vec<Band<i32>>, Quantisation)>>],
) -> Quantisation {
    let gains = pairs
        .iter()
        .map(|(plan, component)| bands[*plan][*component].gains())
        .max_by_key(Vec::len)
        .unwrap_or_else(|| {
            let unit = Rect {
                x0: 0,
                y0: 0,
                x1: 1,
                y1: 1,
            };
            let bands = marker_spec.forward(&[0.0], unit, &analyse_9_7);
            bands.iter().map(|band| band.gain).collect()
        });
    if !marker_spec.irreversible {
        let guard = i32::from(marker_spec.guard_bits);
        let mut needed = vec![0_i32; gains.len()];
        for (plan, component) in pairs {
            let TileComponentBands::Reversible(list) = &bands[*plan][*component] else {
                panic!("a reversible quantisation marker serves a 9-7 tile-component");
            };
            for (slot, band) in needed.iter_mut().zip(list) {
                let magnitude = band.data.iter().map(|value| value.unsigned_abs()).max();
                *slot = (*slot).max(32 - magnitude.unwrap_or(0).leading_zeros() as i32);
            }
        }
        let marker = Quantisation {
            guard_bits: marker_spec.guard_bits,
            style: 0,
            steps: needed
                .iter()
                .map(|bits| (bits + 1 - guard).max(2 - guard).max(0) as u8)
                .map(|exponent| (exponent + marker_spec.finer_steps, 0))
                .collect(),
            deadzones: Vec::new(),
            trellis: false,
        };
        for (plan, component) in pairs {
            let TileComponentBands::Reversible(list) = &bands[*plan][*component] else {
                unreachable!("checked above");
            };
            let effective = marker.effective(&band_levels(list));
            quantised[*plan][*component] = Some((list.clone(), effective));
        }
        return marker;
    }

    let style = match marker_spec.quantisation {
        SyntheticQuantisation::Derived => 1,
        SyntheticQuantisation::Expounded => 2,
    };
    let mut marker = Quantisation {
        guard_bits: marker_spec.guard_bits,
        style,
        steps: irreversible_steps(marker_spec, &gains, precision),
        deadzones: marker_spec.deadzones.clone(),
        trellis: marker_spec.trellis,
    };
    let mut results = Vec::new();
    for (plan, component) in pairs {
        let TileComponentBands::Irreversible(list) = &bands[*plan][*component] else {
            panic!("an irreversible quantisation marker serves a 5-3 tile-component");
        };
        let bits_per_sample = components[*component].bits_per_sample;
        let effective = marker.effective(&band_levels(list));
        let mut component_bands = Vec::new();
        for (index, (band, (exponent, mantissa))) in list.iter().zip(&effective.steps).enumerate() {
            let deadzone = match effective.deadzones[..] {
                [] => 0.0,
                [single] => f64::from(single) / 32_768.0,
                ref each => f64::from(each[index]) / 32_768.0,
            };
            assert!(*exponent <= 31, "synthetic quantisation exponent");
            // E-3: the step from the nominal range R_I + gain_b.
            let power = i32::from(bits_per_sample) + i32::from(band.gain) - i32::from(*exponent);
            let delta = 2_f64.powi(power) * (1.0 + f64::from(*mantissa) / 2048.0);
            // E-2: sign-magnitude quantisation towards zero, which C-4 of
            // Part 2 moves by the deadzone adjustment.
            let data: Vec<i32> = if effective.trellis {
                assert!(effective.deadzones.is_empty(), "one extension per marker");
                let coding = &plans[*plan].components[*component];
                let blocks = coding.block_exponents(band.resolution, band.depths);
                trellis_quantised(band, delta, blocks)
            } else if let Some(masking) = plans[*plan]
                .spec
                .visual_masking
                .iter()
                .find(|masking| {
                    masking.tile.is_none_or(|tile| tile == plans[*plan].index)
                        && masking.component.is_none_or(|index| index == *component)
                })
                .filter(|masking| masking.minimum_level <= band.resolution)
            {
                let coding = &plans[*plan].components[*component];
                masking.quantised(
                    band,
                    (delta, deadzone),
                    marker_spec.guard_bits + exponent - 1,
                    bits_per_sample,
                    coding.block_exponents(band.resolution, band.depths),
                )
            } else {
                band.data
                    .iter()
                    .map(|value| {
                        let magnitude = (value.abs() / delta + deadzone).floor().max(0.0) as i32;
                        if *value < 0.0 { -magnitude } else { magnitude }
                    })
                    .collect()
            };
            let magnitude = data.iter().map(|value| value.unsigned_abs()).max();
            let bits = 32 - magnitude.unwrap_or(0).leading_zeros() as i32;
            marker.guard_bits = marker
                .guard_bits
                .max((bits + 1 - i32::from(*exponent)).max(0) as u8);
            component_bands.push(band.with(data));
        }
        results.push((*plan, *component, component_bands));
    }
    assert!(
        marker.guard_bits <= 7,
        "synthetic quantisation needs too many guard bits"
    );
    assert!(
        marker.guard_bits == marker_spec.guard_bits || marker_spec.visual_masking.is_empty(),
        "masking counts on the bit-planes that the guard bits give"
    );
    for (plan, component, component_bands) in results {
        let effective = marker.effective(&band_levels(&component_bands));
        quantised[plan][component] = Some((component_bands, effective));
    }
    marker
}

/// Quantise the tile-components in the scope of a QPD or QPC as it says.
fn resolve_precinct_quantiser(
    entry: &SyntheticPrecinctQuantiser,
    plans: &[TilePlan],
    bands: &[Vec<TileComponentBands>],
    components: &[SyntheticComponent],
) -> ResolvedPrecinctQuantiser {
    let mut served: Vec<_> = (0..plans.len())
        .filter(|plan| entry.tile.is_none_or(|tile| tile == plans[*plan].index))
        .flat_map(|plan| (0..components.len()).map(move |component| (plan, component)))
        .filter(|(_, component)| entry.component.is_none_or(|index| index == *component))
        .collect();
    let resolutions = |(plan, component): (usize, usize)| match &bands[plan][component] {
        TileComponentBands::Reversible(list) => {
            list.iter().map(|band| band.resolution).collect::<Vec<_>>()
        }
        TileComponentBands::Irreversible(list) => list.iter().map(|band| band.resolution).collect(),
    };
    // One marker cannot give both transforms steps, so a stream that mixes
    // them has it serve those of its first tile-component.
    let (plan, component) = served[0];
    let marker_spec = SyntheticSpec {
        quantisation: entry.quantisation,
        guard_bits: entry.guard_bits,
        finer_steps: entry.finer_steps,
        deadzones: entry.deadzones.clone(),
        trellis: entry.trellis,
        ..plans[plan].components[component].clone()
    };
    served.retain(|(plan, component)| {
        plans[*plan].components[*component].irreversible == marker_spec.irreversible
    });
    let precision = served
        .iter()
        .map(|(_, component)| components[*component].bits_per_sample)
        .max()
        .expect("a precinct quantiser serves a tile-component");
    let mut quantised: Vec<Vec<_>> = plans
        .iter()
        .map(|_| (0..components.len()).map(|_| None).collect())
        .collect();
    let mut marker = resolve_marker(
        &marker_spec,
        precision,
        &served,
        plans,
        bands,
        components,
        &mut quantised,
    );
    let most = served
        .iter()
        .map(|pair| resolutions(*pair))
        .max_by_key(Vec::len)
        .expect("a precinct quantiser serves a tile-component");
    // Only the values of the sub-bands of the level, but the one of the
    // derived style, which serves every level (see Table A.12).
    let mut at = most.iter();
    let mut keep = || {
        at.next()
            .is_none_or(|resolution| *resolution == entry.level)
    };
    if marker.style != 1 {
        if marker.deadzones.len() > 1 {
            let mut deadzones = core::mem::take(&mut marker.deadzones).into_iter();
            marker.steps.retain(|_| {
                let deadzone = deadzones.next().expect("one deadzone per step");
                let kept = keep();
                if kept {
                    marker.deadzones.push(deadzone);
                }
                kept
            });
        } else {
            marker.steps.retain(|_| keep());
        }
    }
    ResolvedPrecinctQuantiser {
        payload: quantisation_payload(&marker),
        quantised,
    }
}

/// Write the QPD and QPC marker segments of the main header, or of one
/// tile-part as its tile and index.
fn push_precinct_quantisers(
    out: &mut Vec<u8>,
    spec: &SyntheticSpec,
    resolved: &[ResolvedPrecinctQuantiser],
    component_count: usize,
    scope: Option<(u16, u8)>,
) {
    for (entry, resolved) in spec.precinct_quantisers.iter().zip(resolved) {
        if entry.tile.map(|tile| (tile, entry.tile_part)) != scope {
            continue;
        }
        let mut payload = Vec::new();
        if let Some(component) = entry.component {
            push_component_index(&mut payload, component_count, component);
        }
        match u8::try_from(entry.precinct) {
            Ok(precinct) => payload.extend([entry.level, precinct]),
            Err(_) => {
                payload.push(entry.level | 0x80);
                payload.extend(entry.precinct.to_be_bytes());
            }
        }
        payload.extend(&resolved.payload);
        let marker = if entry.component.is_some() {
            part2_fixture::QPC
        } else {
            part2_fixture::QPD
        };
        push_segment(out, marker, &payload);
    }
}

/// The trellis coded indices of a sub-band whose signalled step is `step`,
/// each code-block by itself (ISO/IEC 15444-2 D.2). The precincts bound no
/// code-block that the exponents of [`SyntheticSpec::block_exponents`] do not.
fn trellis_quantised(band: &Band<f64>, step: f64, (block_x, block_y): (u8, u8)) -> Vec<i32> {
    let rect = band.rect;
    let mut indices = vec![0; band.data.len()];
    if rect.is_empty() {
        return indices;
    }
    for block_row in rect.y0 >> block_y..rect.y1.div_ceil(1 << block_y) {
        for block_column in rect.x0 >> block_x..rect.x1.div_ceil(1 << block_x) {
            let block = rect.intersect(Rect {
                x0: block_column << block_x,
                y0: block_row << block_y,
                x1: (block_column + 1) << block_x,
                y1: (block_row + 1) << block_y,
            });
            // Stripes of four rows from the top of the code-block, each
            // column by column.
            let mut scan = Vec::new();
            for stripe in (block.y0..block.y1).step_by(4) {
                for x in block.x0..block.x1 {
                    for y in stripe..block.y1.min(stripe + 4) {
                        scan.push(((y - rect.y0) * rect.width() + (x - rect.x0)) as usize);
                    }
                }
            }
            // The union quantisers divide the signalled step in two.
            let values: Vec<f64> = scan
                .iter()
                .map(|at| band.data[*at] / (step / 2.0))
                .collect();
            for (at, index) in scan.into_iter().zip(trellis_indices(&values)) {
                indices[at] = index;
            }
        }
    }
    indices
}

/// The value, in steps of the union quantisers, that `index` stands for in the
/// first or second of them, before the quantiser swaps the signs of 1 and -1
/// in the second.
fn union_value(second: bool, index: i32) -> i32 {
    match (index.signum(), second) {
        (1, false) => 2 * index - 1,
        (-1, true) => 2 * index + 1,
        _ => 2 * index,
    }
}

/// The indices along the path through the trellis whose squared error is
/// least, by the Viterbi algorithm (D.3). A state is the parities it depends
/// on, latest first, so that the state's number has the first as its highest
/// bit.
pub(crate) fn trellis_indices(values: &[f64]) -> Vec<i32> {
    let mut costs = [f64::INFINITY; 8];
    costs[0] = 0.0;
    let mut decisions = Vec::with_capacity(values.len());
    for value in values {
        let mut next = [f64::INFINITY; 8];
        let mut chosen = [(0_usize, 0_i32); 8];
        for (state, cost) in costs.iter().enumerate() {
            let bits = [state >> 2 & 1, state >> 1 & 1, state & 1];
            let second = bits[1] == 1;
            let nearest = (value / 2.0).round() as i32;
            for index in nearest - 2..=nearest + 2 {
                let error = value - f64::from(union_value(second, index));
                let cost = cost + error * error;
                let parity = index.unsigned_abs() as usize % 2;
                let target = (bits[0] + bits[2] + parity) % 2 * 4 + bits[0] * 2 + bits[1];
                if cost < next[target] {
                    next[target] = cost;
                    let swapped = second && index.abs() == 1;
                    chosen[target] = (state, if swapped { -index } else { index });
                }
            }
        }
        costs = next;
        decisions.push(chosen);
    }
    let mut state = (0..8)
        .min_by(|left, right| costs[*left].total_cmp(&costs[*right]))
        .unwrap_or(0);
    let mut indices = Vec::with_capacity(values.len());
    for chosen in decisions.iter().rev() {
        let (previous, index) = chosen[state];
        indices.push(index);
        state = previous;
    }
    indices.reverse();
    indices
}

#[derive(Debug, Clone)]
struct Band<T> {
    /// 0 for LL, 1 for HL, 2 for LH and 3 for HH: the orientation whose zero
    /// coding contexts the band uses.
    kind: u8,
    /// The base two logarithm of the band's gain (E.1.1.1).
    gain: u8,
    resolution: u8,
    /// The splits across and down from the band's resolution level.
    depths: (u8, u8),
    /// n_b: the levels between the band and the tile-component, a split in
    /// one direction being half a level.
    half_levels: u8,
    /// Absolute sub-band bounds (B-15).
    rect: Rect,
    data: Vec<T>,
}

/// One-dimensional analysis of a signal whose first sample sits at absolute
/// coordinate `i0`. Returns the low-pass then the high-pass samples.
type Analysis<'a, T> = &'a dyn Fn(&[T], i64) -> (Vec<T>, Vec<T>);

impl<T> Band<T> {
    /// The band with other samples.
    fn with<U>(&self, data: Vec<U>) -> Band<U> {
        Band {
            kind: self.kind,
            gain: self.gain,
            resolution: self.resolution,
            depths: self.depths,
            half_levels: self.half_levels,
            rect: self.rect,
            data,
        }
    }

    fn map<U>(&self, value: impl FnMut(&T) -> U) -> Band<U> {
        self.with(self.data.iter().map(value).collect())
    }

    /// The parts of the band by ascending index, split across and down or
    /// one of the two. Each has the gain and depths of its place, and the
    /// kind of the first split.
    fn split(&self, (across, down): (bool, bool), analyse: Analysis<'_, T>) -> Vec<Self>
    where
        T: Copy + Default,
    {
        let bounds = |start: u64, end: u64, divided: bool| match divided {
            true => vec![(start.div_ceil(2), end.div_ceil(2)), (start / 2, end / 2)],
            false => vec![(start, end)],
        };
        let (width, height) = (self.rect.width() as usize, self.rect.height() as usize);
        let lines = |line: Vec<T>, start: u64, divided: bool| match divided {
            true => {
                let (low, high) = analyse(&line, start as i64);
                vec![low, high]
            }
            false => vec![line],
        };
        // By row part, then by column: the samples of each column.
        let mut columns = vec![Vec::new(); 1 + usize::from(down)];
        for x in 0..width {
            let column = (0..height).map(|y| self.data[y * width + x]).collect();
            for (part, samples) in lines(column, self.rect.y0, down).into_iter().enumerate() {
                columns[part].push(samples);
            }
        }
        let mut parts = Vec::new();
        for (row_part, (y0, y1)) in bounds(self.rect.y0, self.rect.y1, down)
            .into_iter()
            .enumerate()
        {
            let mut data = vec![Vec::new(); 1 + usize::from(across)];
            for y in 0..(y1 - y0) as usize {
                let row = columns[row_part].iter().map(|column| column[y]).collect();
                for (part, samples) in lines(row, self.rect.x0, across).into_iter().enumerate() {
                    data[part].extend(samples);
                }
            }
            for ((column_part, (x0, x1)), data) in bounds(self.rect.x0, self.rect.x1, across)
                .into_iter()
                .enumerate()
                .zip(data)
            {
                parts.push(Self {
                    kind: match self.depths {
                        (0, 0) => (column_part + 2 * row_part) as u8,
                        _ => self.kind,
                    },
                    gain: self.gain + (column_part + row_part) as u8,
                    resolution: self.resolution,
                    depths: (
                        self.depths.0 + u8::from(across),
                        self.depths.1 + u8::from(down),
                    ),
                    half_levels: self.half_levels + u8::from(across) + u8::from(down),
                    rect: Rect { x0, y0, x1, y1 },
                    data,
                });
            }
        }
        parts
    }
}

/// The levels n_b of `bands`, which are whole where they matter.
fn band_levels<T>(bands: &[Band<T>]) -> Vec<u8> {
    bands.iter().map(|band| band.half_levels / 2).collect()
}

/// Append the coded bands that `structure` makes of `band`, by ascending
/// index.
fn push_bands<T: Copy + Default>(
    band: Band<T>,
    structure: &SyntheticBand,
    analyse: Analysis<'_, T>,
    bands: &mut Vec<Band<T>>,
) {
    if *structure == SyntheticBand::Coded {
        bands.push(band);
        return;
    }
    let parts = band.split(structure.directions(), analyse);
    assert_eq!(parts.len(), structure.parts().len(), "every part is given");
    for (part, structure) in parts.into_iter().zip(structure.parts()) {
        push_bands(part, structure, analyse, bands);
    }
}

impl SyntheticSpec {
    /// The sub-bands of a tile-component in QCD order.
    fn forward<T: Copy + Default>(
        &self,
        plane: &[T],
        rect: Rect,
        analyse: Analysis<'_, T>,
    ) -> Vec<Band<T>> {
        let Some(decomposition) = &self.decomposition else {
            return forward_dwt(plane, rect, self.decomposition_levels, analyse);
        };
        let whole = |resolution, half_levels, rect, data| Band {
            kind: 0,
            gain: 0,
            resolution,
            depths: (0, 0),
            half_levels,
            rect,
            data,
        };
        let mut low = whole(self.decomposition_levels, 0, rect, plane.to_vec());
        let mut levels = Vec::new();
        for structure in &decomposition.levels {
            let mut parts = low.split(structure.directions(), analyse).into_iter();
            let next = parts.next().expect("a level splits its band");
            assert_eq!(parts.len(), structure.parts().len(), "every part is given");
            let mut bands = Vec::new();
            for (part, structure) in parts.zip(structure.parts()) {
                push_bands(part, structure, analyse, &mut bands);
            }
            levels.push(bands);
            low = whole(low.resolution - 1, next.half_levels, next.rect, next.data);
        }
        let mut bands = vec![low];
        bands.extend(levels.into_iter().rev().flatten());
        bands
    }
}

/// Forward 2D analysis on absolute coordinates (F.4.2): each level runs the
/// vertical then the horizontal 1D analysis. Returns bands in QCD order: the
/// lowest LL first, then HL, LH and HH from the deepest level outwards.
fn forward_dwt<T: Copy + Default>(
    plane: &[T],
    rect: Rect,
    levels: u8,
    analyse: Analysis<'_, T>,
) -> Vec<Band<T>> {
    let mut current = plane.to_vec();
    let mut current_rect = rect;
    let mut details: Vec<[Band<T>; 3]> = Vec::new();
    for _ in 0..levels {
        let Rect { x0, y0, x1, y1 } = current_rect;
        let width = current_rect.width() as usize;
        let height = current_rect.height() as usize;
        let low_rect = Rect {
            x0: x0.div_ceil(2),
            y0: y0.div_ceil(2),
            x1: x1.div_ceil(2),
            y1: y1.div_ceil(2),
        };
        let high_rect = Rect {
            x0: x0 / 2,
            y0: y0 / 2,
            x1: x1 / 2,
            y1: y1 / 2,
        };
        let low_height = low_rect.height() as usize;
        let mut vertical = vec![T::default(); width * height];
        for x in 0..width {
            let column: Vec<T> = (0..height).map(|y| current[y * width + x]).collect();
            let (low, high) = analyse(&column, y0 as i64);
            for (y, value) in low.iter().chain(high.iter()).enumerate() {
                vertical[y * width + x] = *value;
            }
        }
        let low_width = low_rect.width() as usize;
        let high_width = high_rect.width() as usize;
        let high_height = high_rect.height() as usize;
        let mut quadrants = [
            Vec::with_capacity(low_width * low_height),
            Vec::with_capacity(high_width * low_height),
            Vec::with_capacity(low_width * high_height),
            Vec::with_capacity(high_width * high_height),
        ];
        for y in 0..height {
            let row = &vertical[y * width..(y + 1) * width];
            let (low, high) = analyse(row, x0 as i64);
            let (low_target, high_target) = if y < low_height { (0, 1) } else { (2, 3) };
            quadrants[low_target].extend_from_slice(&low);
            quadrants[high_target].extend_from_slice(&high);
        }
        let [low_low, high_low, low_high, high_high] = quadrants;
        let resolution = levels - details.len() as u8;
        let half_levels = 2 * (details.len() as u8 + 1);
        let band = |kind: u8, rect: Rect, data: Vec<T>| Band {
            kind,
            gain: subband_gain(kind),
            resolution,
            depths: (1, 1),
            half_levels,
            rect,
            data,
        };
        details.push([
            band(
                1,
                Rect {
                    x0: high_rect.x0,
                    y0: low_rect.y0,
                    x1: high_rect.x1,
                    y1: low_rect.y1,
                },
                high_low,
            ),
            band(
                2,
                Rect {
                    x0: low_rect.x0,
                    y0: high_rect.y0,
                    x1: low_rect.x1,
                    y1: high_rect.y1,
                },
                low_high,
            ),
            band(3, high_rect, high_high),
        ]);
        current = low_low;
        current_rect = low_rect;
    }
    let mut bands = vec![Band {
        kind: 0,
        gain: 0,
        resolution: 0,
        depths: (0, 0),
        half_levels: 2 * levels,
        rect: current_rect,
        data: current,
    }];
    for level in details.into_iter().rev() {
        bands.extend(level);
    }
    bands
}

/// Periodic symmetric extension (F-4): the source index of absolute
/// coordinate `i` for a signal of `length` samples starting at `i0`.
fn extension_index(i: i64, i0: i64, length: usize) -> usize {
    let period = 2 * (length as i64 - 1);
    let offset = (i - i0).rem_euclid(period);
    offset.min(period - offset) as usize
}

/// Split `y`, indexed from absolute coordinate `first`, into the even
/// (low-pass) and odd (high-pass) samples of `[i0, i0 + length)`.
fn deinterleave<T: Copy>(y: &[T], first: i64, i0: i64, length: usize) -> (Vec<T>, Vec<T>) {
    let mut low = Vec::new();
    let mut high = Vec::new();
    for i in i0..i0 + length as i64 {
        let value = y[(i - first) as usize];
        if i.rem_euclid(2) == 0 {
            low.push(value);
        } else {
            high.push(value);
        }
    }
    (low, high)
}

/// F.4.8.1 reversible 5-3 analysis with the F.4.6 length-one rule.
fn analyse_5_3(signal: &[i32], i0: i64) -> (Vec<i32>, Vec<i32>) {
    let length = signal.len();
    match length {
        0 => return (Vec::new(), Vec::new()),
        1 if i0.rem_euclid(2) == 0 => return (vec![signal[0]], Vec::new()),
        1 => return (Vec::new(), vec![2 * signal[0]]),
        _ => {}
    }
    let i1 = i0 + length as i64;
    let first = i0 - 2;
    let x = |i: i64| i64::from(signal[extension_index(i, i0, length)]);
    let mut y = vec![0_i64; length + 4];
    for i in (i0 - 1)..(i1 + 1) {
        if i.rem_euclid(2) == 1 {
            y[(i - first) as usize] = x(i) - (x(i - 1) + x(i + 1)).div_euclid(2);
        }
    }
    for i in i0..i1 {
        if i.rem_euclid(2) == 0 {
            let at = (i - first) as usize;
            y[at] = x(i) + (y[at - 1] + y[at + 1] + 2).div_euclid(4);
        }
    }
    let y: Vec<i32> = y
        .into_iter()
        .map(|value| i32::try_from(value).expect("5-3 coefficient fits i32"))
        .collect();
    deinterleave(&y, first, i0, length)
}

/// Table F.4 lifting parameters.
const ALPHA: f64 = -1.586_134_342_059_924;
const BETA: f64 = -0.052_980_118_572_961;
const GAMMA: f64 = 0.882_911_075_530_934;
const DELTA: f64 = 0.443_506_852_043_971;
const K: f64 = 1.230_174_104_914_001;

/// F.4.8.2 irreversible 9-7 analysis with the F.4.6 length-one rule.
fn analyse_9_7(signal: &[f64], i0: i64) -> (Vec<f64>, Vec<f64>) {
    let length = signal.len();
    match length {
        0 => return (Vec::new(), Vec::new()),
        1 if i0.rem_euclid(2) == 0 => return (vec![signal[0]], Vec::new()),
        1 => return (Vec::new(), vec![2.0 * signal[0]]),
        _ => {}
    }
    let i1 = i0 + length as i64;
    let first = i0 - 4;
    let mut y: Vec<f64> = (first..i1 + 4)
        .map(|i| signal[extension_index(i, i0, length)])
        .collect();
    let at = |i: i64| (i - first) as usize;
    let lift = |y: &mut Vec<f64>, from: i64, to: i64, parity: i64, weight: f64| {
        for i in from..to {
            if i.rem_euclid(2) == parity {
                y[at(i)] += weight * (y[at(i - 1)] + y[at(i + 1)]);
            }
        }
    };
    lift(&mut y, i0 - 3, i1 + 3, 1, ALPHA);
    lift(&mut y, i0 - 2, i1 + 2, 0, BETA);
    lift(&mut y, i0 - 1, i1 + 1, 1, GAMMA);
    lift(&mut y, i0, i1, 0, DELTA);
    for i in i0..i1 {
        if i.rem_euclid(2) == 1 {
            y[at(i)] *= K;
        } else {
            y[at(i)] /= K;
        }
    }
    deinterleave(&y, first, i0, length)
}

#[derive(Debug, Clone)]
struct CodeBlock {
    data: Vec<u8>,
    /// Pass ranges of each independently terminated codeword segment.
    segments: Vec<(u16, u16, usize)>,
    missing_bitplanes: u8,
    /// Passes contributed in each layer.
    layer_passes: Vec<u16>,
    included: bool,
    passes_sent: u16,
    bytes_sent: usize,
    lblock: u32,
    /// The first non-empty length field starts with a 0 bit, with `Lblock`
    /// above 3 (ISO/IEC 15444-15 clause A.4).
    ht_signature: bool,
    /// The first contributing layer carries no bytes.
    zero_length_lead: bool,
}

impl CodeBlock {
    fn first_layer(&self) -> u32 {
        self.layer_passes
            .iter()
            .position(|passes| *passes > 0)
            .map_or(u32::MAX, |layer| layer as u32)
    }
}

#[derive(Debug, Clone)]
struct PrecinctBand {
    blocks: Vec<CodeBlock>,
    inclusion: TagTree,
    zero_bitplanes: TagTree,
}

#[derive(Debug, Clone)]
struct Precinct {
    bands: Vec<PrecinctBand>,
}

/// Whether a sub-band coefficient lies in the synthetic region of interest:
/// all of the lowest sub-band and a fixed diagonal pattern elsewhere.
fn in_region_of_interest(kind: u8, x: u64, y: u64) -> bool {
    kind == 0 || (x + y).is_multiple_of(3)
}

fn build_resolution<'a>(
    spec: &SyntheticSpec,
    component: usize,
    bands: &[Band<i32>],
    quantiser: &dyn Fn(usize) -> (&'a Vec<Band<i32>>, &'a Quantisation),
    roi_shift: Option<u8>,
    resolution: u8,
    serial: &mut usize,
) -> ((u64, u64), Vec<Precinct>) {
    let rect = spec.resolution_rect(component, resolution);
    let (ppx, ppy) = spec.precinct_exponents(resolution);
    // B-16: the precinct partition is anchored at the resolution's origin.
    let (first_x, first_y, columns, rows) = if rect.is_empty() {
        (0, 0, 0, 0)
    } else {
        let first_x = rect.x0 >> ppx;
        let first_y = rect.y0 >> ppy;
        (
            first_x,
            first_y,
            rect.x1.div_ceil(1 << ppx) - first_x,
            rect.y1.div_ceil(1 << ppy) - first_y,
        )
    };
    let band_indices: Vec<usize> = (0..bands.len())
        .filter(|index| bands[*index].resolution == resolution)
        .collect();
    let mut precincts = Vec::new();
    let mut scratch = tier1::CodeBlockEncodeScratch::default();
    for row in 0..rows {
        for column in 0..columns {
            let mut precinct_bands = Vec::new();
            let (bands, quantisation) = quantiser((row * columns + column) as usize);
            for &band_index in &band_indices {
                let band = &bands[band_index];
                let (band_ppx, band_ppy) = spec.band_precinct_exponents(resolution, band.depths);
                let (block_x, block_y) = spec.block_exponents(resolution, band.depths);
                let band_width = band.rect.width() as usize;
                // The precinct in sub-band coordinates, clipped to the band.
                let region = band.rect.intersect(Rect {
                    x0: (first_x + column) << band_ppx,
                    y0: (first_y + row) << band_ppy,
                    x1: (first_x + column + 1) << band_ppx,
                    y1: (first_y + row + 1) << band_ppy,
                });
                let (first_block_x, first_block_y, end_x, end_y) = if region.is_empty() {
                    (0, 0, 0, 0)
                } else {
                    (
                        region.x0 >> block_x,
                        region.y0 >> block_y,
                        region.x1.div_ceil(1 << block_x),
                        region.y1.div_ceil(1 << block_y),
                    )
                };
                let block_columns = (end_x - first_block_x) as usize;
                let block_rows = (end_y - first_block_y) as usize;
                let mut blocks = Vec::new();
                for block_row in first_block_y..end_y {
                    for block_column in first_block_x..end_x {
                        let block = region.intersect(Rect {
                            x0: block_column << block_x,
                            y0: block_row << block_y,
                            x1: (block_column + 1) << block_x,
                            y1: (block_row + 1) << block_y,
                        });
                        let mut coefficients = Vec::new();
                        for y in block.y0..block.y1 {
                            let start = (y - band.rect.y0) as usize * band_width
                                + (block.x0 - band.rect.x0) as usize;
                            coefficients.extend_from_slice(
                                &band.data[start..start + block.width() as usize],
                            );
                        }
                        let mut available =
                            quantisation.guard_bits + quantisation.steps[band_index].0 - 1;
                        if let Some(shift) = roi_shift {
                            // H.2: scale the region up by 2^s; the background
                            // must stay below 2^s.
                            let positions = (block.y0..block.y1)
                                .flat_map(|y| (block.x0..block.x1).map(move |x| (x, y)));
                            for (value, (x, y)) in coefficients.iter_mut().zip(positions) {
                                if in_region_of_interest(band.kind, x, y) {
                                    *value <<= shift;
                                } else {
                                    assert!(
                                        value.unsigned_abs() >> shift == 0,
                                        "the Maxshift value must exceed every background magnitude"
                                    );
                                }
                            }
                            available += shift;
                        }
                        blocks.push(encode_block(
                            spec,
                            &coefficients,
                            (block.width() as usize, block.height() as usize),
                            band.kind,
                            available,
                            *serial,
                            &mut scratch,
                        ));
                        *serial += 1;
                    }
                }
                let inclusion = TagTree::new(
                    block_columns,
                    block_rows,
                    &blocks
                        .iter()
                        .map(CodeBlock::first_layer)
                        .collect::<Vec<_>>(),
                );
                let zero_bitplanes = TagTree::new(
                    block_columns,
                    block_rows,
                    &blocks
                        .iter()
                        .map(|block| u32::from(block.missing_bitplanes))
                        .collect::<Vec<_>>(),
                );
                precinct_bands.push(PrecinctBand {
                    blocks,
                    inclusion,
                    zero_bitplanes,
                });
            }
            precincts.push(Precinct {
                bands: precinct_bands,
            });
        }
    }
    ((columns, rows), precincts)
}

fn encode_block(
    spec: &SyntheticSpec,
    coefficients: &[i32],
    (width, height): (usize, usize),
    kind: u8,
    available_bitplanes: u8,
    serial: usize,
    scratch: &mut tier1::CodeBlockEncodeScratch,
) -> CodeBlock {
    let mixed = spec.code_block_style & MIXED_CODE_BLOCKS == MIXED_CODE_BLOCKS;
    let classic_in_mixed = mixed && spec.mixed_classic_blocks && serial % 2 == 1;
    if spec.code_block_style & HT_CODE_BLOCKS != 0 && !classic_in_mixed {
        return encode_ht_block(
            spec,
            coefficients,
            (width, height),
            available_bitplanes,
            serial,
        );
    }
    let subband = match kind {
        0 => tier1::Subband::LowLow,
        1 => tier1::Subband::HighLow,
        2 => tier1::Subband::LowHigh,
        _ => tier1::Subband::HighHigh,
    };
    let mut data = Vec::new();
    let mut lengths = Vec::new();
    let block_spec = tier1::CodeBlockEncodeSpec {
        dimensions: tier1::CodeBlockDimensions::new(width as u16, height as u16)
            .expect("synthetic code-block dimensions"),
        subband,
        available_bitplanes,
        code_block_style: spec.code_block_style & 0x3f,
    };
    // SXcod 1 to 3 start the bypass in the second to the fourth bit-plane,
    // each of which has three passes but the first, which has one.
    let bypass = spec.bypass_start.filter(|start| *start > 0);
    let encoded = match bypass {
        Some(start) => tier1::encode_code_block_with_bypass_from(
            coefficients,
            width,
            block_spec,
            start + 1,
            &mut data,
            tier1::CodeBlockEncodeDetail::Segments(&mut lengths),
            scratch,
        ),
        None => tier1::encode_baseline_code_block_segments_with_scratch(
            coefficients,
            block_spec,
            &mut data,
            &mut lengths,
            scratch,
        ),
    }
    .expect("synthetic code-block encode");
    let first_raw = bypass.map_or(10, |start| 3 * u16::from(start) - 2);
    let layers = usize::from(spec.layers);
    let mut layer_passes = vec![0_u16; layers];
    let mut segments = Vec::new();
    if encoded.included && encoded.pass_count > 0 {
        let passes = encoded.pass_count;
        let bounds = segment_bounds(spec.code_block_style & 0x3f, passes, first_raw);
        assert_eq!(bounds.len(), lengths.len(), "segment count");
        assert_eq!(lengths.iter().sum::<usize>(), data.len());
        segments = bounds
            .into_iter()
            .zip(lengths)
            .map(|((start, end), length)| (start, end, length))
            .collect();
        // Vary the first contributing layer and spread passes over the rest.
        let first = serial % layers;
        let span = (layers - first) as u16;
        for (offset, slot) in layer_passes[first..].iter_mut().enumerate() {
            let offset = offset as u16;
            *slot = passes / span + u16::from(offset < passes % span);
        }
    }
    let zero_length_lead = classic_in_mixed
        && serial % 4 == 1
        && layer_passes.iter().filter(|passes| **passes > 0).count() > 1;
    if classic_in_mixed && spec.undecided_mixed_block == Some(serial) {
        assert!(
            !segments.is_empty(),
            "the undecided code-block codes passes"
        );
        data.clear();
        for segment in &mut segments {
            segment.2 = 0;
        }
    }
    CodeBlock {
        data,
        segments,
        missing_bitplanes: encoded.missing_bitplanes,
        layer_passes,
        included: false,
        passes_sent: 0,
        bytes_sent: 0,
        lblock: 3,
        ht_signature: false,
        zero_length_lead,
    }
}

/// SPcod/SPcoc bit 6: the tile-component codes HT code-blocks.
const HT_CODE_BLOCKS: u8 = 0x40;
/// SPcod/SPcoc bits 6 and 7: the tile-component mixes classic and HT
/// code-blocks.
const MIXED_CODE_BLOCKS: u8 = 0xc0;

/// Code one HT code-block as a single Cleanup pass whose bit-plane is the
/// least significant, so every magnitude bit is coded and the code-block is
/// lossless; its whole contribution goes in one layer.
fn encode_ht_block(
    spec: &SyntheticSpec,
    coefficients: &[i32],
    (width, height): (usize, usize),
    available_bitplanes: u8,
    serial: usize,
) -> CodeBlock {
    let encoded = emuella_j2k_ht::encode_ht_cleanup_block(
        coefficients,
        width as u16,
        height as u16,
        width,
        available_bitplanes,
    )
    .expect("synthetic HT code-block encode");
    let layers = usize::from(spec.layers);
    let mut layer_passes = vec![0_u16; layers];
    let signature =
        spec.code_block_style & MIXED_CODE_BLOCKS == MIXED_CODE_BLOCKS && spec.mixed_classic_blocks;
    let (data, segments, missing_bitplanes) = match encoded {
        Some(block) => {
            assert_eq!(block.coding_passes, 1);
            let layer = serial % layers;
            let length = block.segment.len();
            let missing = block.missing_most_significant_bitplanes;
            if signature && layer > 0 && missing > 0 {
                // One zero-length placeholder set: S_blk = P + P0 (Annex
                // B.3), so P falls by one.
                layer_passes[layer - 1] = 3;
                layer_passes[layer] = 1;
                (block.segment, vec![(0, 3, 0), (3, 4, length)], missing - 1)
            } else {
                layer_passes[layer] = 1;
                (block.segment, vec![(0, 1, length)], missing)
            }
        }
        None => (Vec::new(), Vec::new(), 0),
    };
    CodeBlock {
        data,
        segments,
        missing_bitplanes,
        layer_passes,
        included: false,
        passes_sent: 0,
        bytes_sent: 0,
        lblock: 3,
        ht_signature: signature,
        zero_length_lead: false,
    }
}

/// Every coding specification a synthetic codestream uses.
fn coding_specs(spec: &SyntheticSpec) -> impl Iterator<Item = &SyntheticSpec> {
    core::iter::once(spec)
        .chain(spec.component_coding.iter().map(|(_, coding)| coding))
        .chain(spec.tile_overrides.iter().flat_map(|tile| {
            core::iter::once(&tile.coding)
                .chain(tile.component_coding.iter().map(|(_, coding)| coding))
        }))
}

/// The Part 15 CAP payload for a synthetic HTONLY codestream: Pcap^15 and
/// Ccap^15 with the HTONLY, single-HT-set code-block population, the
/// irreversible, heterogeneous and RGN bits as the spec needs them, and the
/// largest cleanup magnitude bound that Ccap^15 encodes with unit steps.
fn ht_capability_payload(spec: &SyntheticSpec) -> Vec<u8> {
    let irreversible = coding_specs(spec).any(|coding| coding.irreversible);
    let heterogeneous = !spec.tile_overrides.is_empty()
        || spec.packet_headers == SyntheticPacketHeaders::Ppt
        || spec.rois.iter().any(|roi| roi.tile.is_some());
    let ccap = spec.part15_population
        | (u16::from(!spec.rois.is_empty()) << 12)
        | (u16::from(heterogeneous) << 11)
        | (u16::from(irreversible) << 5)
        | 19;
    let mut payload = (1_u32 << (32 - 15)).to_be_bytes().to_vec();
    payload.extend_from_slice(&ccap.to_be_bytes());
    payload
}

/// Pass ranges of the terminated codeword segments for a code-block style
/// whose bypass starts with the pass `first_raw`.
fn segment_bounds(style: u8, passes: u16, first_raw: u16) -> Vec<(u16, u16)> {
    const BYPASS: u8 = 0x01;
    const TERMINATE_EACH_PASS: u8 = 0x04;
    if style & TERMINATE_EACH_PASS != 0 {
        return (0..passes).map(|pass| (pass, pass + 1)).collect();
    }
    if style & BYPASS == 0 || passes <= first_raw {
        return vec![(0, passes)];
    }
    let mut bounds = vec![(0, first_raw)];
    let mut start = first_raw;
    let mut raw = true;
    while start < passes {
        let end = (start + if raw { 2 } else { 1 }).min(passes);
        bounds.push((start, end));
        start = end;
        raw = !raw;
    }
    bounds
}

impl Precinct {
    fn packet(&mut self, layer: u16) -> (Vec<u8>, Vec<u8>) {
        let layer_index = usize::from(layer);
        let mut writer = BitWriter::default();
        let mut body = Vec::new();
        let any = self.bands.iter().any(|band| {
            band.blocks
                .iter()
                .any(|block| block.layer_passes[layer_index] > 0)
        });
        writer.bit(any);
        if any {
            for band in &mut self.bands {
                for index in 0..band.blocks.len() {
                    let block = &mut band.blocks[index];
                    let passes = block.layer_passes[layer_index];
                    if block.included {
                        writer.bit(passes > 0);
                    } else {
                        band.inclusion
                            .encode(index, u32::from(layer) + 1, &mut writer);
                        if passes == 0 {
                            continue;
                        }
                        let zero = u32::from(block.missing_bitplanes);
                        band.zero_bitplanes.encode(index, zero + 1, &mut writer);
                        block.included = true;
                    }
                    if passes == 0 {
                        continue;
                    }
                    write_pass_count(&mut writer, passes);
                    let pieces = contribution_pieces(block, passes);
                    let mut needed = pieces
                        .iter()
                        .map(|(piece_passes, length)| {
                            let bits = usize::BITS - length.leading_zeros();
                            bits.saturating_sub(piece_passes.ilog2())
                        })
                        .max()
                        .unwrap_or(0);
                    if block.ht_signature
                        && block.bytes_sent == 0
                        && pieces.iter().any(|(_, length)| *length != 0)
                    {
                        // One spare bit makes the length field start with 0.
                        needed = (needed + 1).max(4);
                    }
                    while block.lblock < needed {
                        writer.bit(true);
                        block.lblock += 1;
                    }
                    writer.bit(false);
                    for (piece_passes, length) in &pieces {
                        let bits = block.lblock + piece_passes.ilog2();
                        writer.bits(*length as u32, bits);
                        let start = block.bytes_sent;
                        body.extend_from_slice(&block.data[start..start + length]);
                        block.bytes_sent += length;
                    }
                    block.passes_sent += passes;
                }
            }
        }
        (writer.finish(), body)
    }
}

/// Split one layer's passes at segment terminations. A segment that spans
/// layers is divided in proportion to its passes; the final layer that
/// touches it receives the remainder.
fn contribution_pieces(block: &CodeBlock, passes: u16) -> Vec<(u16, usize)> {
    let start = block.passes_sent;
    let end = start + passes;
    let mut pieces = Vec::new();
    for &(segment_start, segment_end, length) in &block.segments {
        let from = start.max(segment_start);
        let to = end.min(segment_end);
        if from >= to {
            continue;
        }
        let span = usize::from(segment_end - segment_start);
        let lead = if block.zero_length_lead {
            block
                .layer_passes
                .iter()
                .copied()
                .find(|passes| *passes > 0)
                .unwrap_or(0)
        } else {
            0
        };
        let offset = |pass: u16| {
            if pass <= lead {
                0
            } else {
                length * usize::from(pass - segment_start) / span
            }
        };
        pieces.push((to - from, offset(to) - offset(from)));
    }
    pieces
}

fn write_pass_count(writer: &mut BitWriter, passes: u16) {
    match passes {
        1 => writer.bit(false),
        2 => writer.bits(0b10, 2),
        3..=5 => writer.bits(0b1100 | u32::from(passes - 3), 4),
        6..=36 => writer.bits((0b1111 << 5) | u32::from(passes - 6), 9),
        37..=164 => writer.bits((0b1_1111_1111 << 7) | u32::from(passes - 37), 16),
        _ => panic!("pass count outside Part 1 range"),
    }
}

#[derive(Debug, Clone)]
struct TagTree {
    /// (width, height, first node) per level, leaves first.
    levels: Vec<(usize, usize, usize)>,
    value: Vec<u32>,
    low: Vec<u32>,
    known: Vec<bool>,
}

impl TagTree {
    fn new(width: usize, height: usize, leaves: &[u32]) -> Self {
        let mut levels = Vec::new();
        let (mut level_width, mut level_height, mut first) = (width, height, 0);
        loop {
            levels.push((level_width, level_height, first));
            first += level_width * level_height;
            if level_width <= 1 && level_height <= 1 {
                break;
            }
            level_width = level_width.div_ceil(2);
            level_height = level_height.div_ceil(2);
        }
        let mut value = vec![u32::MAX; first];
        value[..leaves.len()].copy_from_slice(leaves);
        for level in 1..levels.len() {
            let (child_width, child_height, child_first) = levels[level - 1];
            let (parent_width, _, parent_first) = levels[level];
            for y in 0..child_height {
                for x in 0..child_width {
                    let parent = parent_first + (y / 2) * parent_width + x / 2;
                    let child = value[child_first + y * child_width + x];
                    value[parent] = value[parent].min(child);
                }
            }
        }
        Self {
            levels,
            low: vec![0; first],
            known: vec![false; first],
            value,
        }
    }

    fn encode(&mut self, leaf: usize, threshold: u32, writer: &mut BitWriter) {
        let (leaf_width, _, _) = self.levels[0];
        let (x, y) = (leaf % leaf_width, leaf / leaf_width);
        let path: Vec<usize> = self
            .levels
            .iter()
            .enumerate()
            .map(|(level, (width, _, first))| first + (y >> level) * width + (x >> level))
            .collect();
        let mut low = 0;
        for &node in path.iter().rev() {
            if self.low[node] < low {
                self.low[node] = low;
            } else {
                low = self.low[node];
            }
            while low < threshold {
                if low >= self.value[node] {
                    if !self.known[node] {
                        writer.bit(true);
                        self.known[node] = true;
                    }
                    break;
                }
                writer.bit(false);
                low += 1;
            }
            self.low[node] = low;
        }
    }
}

/// Packet-header bit writer with the Annex B bit-stuffing rule: a byte that
/// follows 0xFF carries only seven bits.
#[derive(Debug, Default)]
struct BitWriter {
    bytes: Vec<u8>,
    current: u8,
    filled: u8,
    stuffed: bool,
}

impl BitWriter {
    fn bit(&mut self, value: bool) {
        self.current = (self.current << 1) | u8::from(value);
        self.filled += 1;
        let capacity = if self.stuffed { 7 } else { 8 };
        if self.filled == capacity {
            self.bytes.push(self.current);
            self.stuffed = self.current == 0xff;
            self.current = 0;
            self.filled = 0;
        }
    }

    fn bits(&mut self, value: u32, count: u32) {
        for shift in (0..count).rev() {
            self.bit((value >> shift) & 1 == 1);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.filled > 0 {
            let capacity = if self.stuffed { 7 } else { 8 };
            self.bytes.push(self.current << (capacity - self.filled));
            self.stuffed = false;
        }
        if self.stuffed {
            self.bytes.push(0);
        }
        self.bytes
    }
}

fn packet_order(
    spec: &SyntheticSpec,
    component_specs: &[SyntheticSpec],
    grid: &[Vec<(u64, u64)>],
) -> Vec<(u16, u8, usize, usize, usize)> {
    let component_count = component_specs.len();
    let component_levels = |component: usize| component_specs[component].decomposition_levels;
    let levels = component_specs
        .iter()
        .map(|coding| coding.decomposition_levels)
        .max()
        .unwrap_or(spec.decomposition_levels);
    let volumes: Vec<SyntheticPoc> = if spec.pocs.is_empty() {
        vec![SyntheticPoc {
            resolution_start: 0,
            component_start: 0,
            layer_end: spec.layers,
            resolution_end: levels + 1,
            component_end: component_count as u16,
            progression: spec.progression,
        }]
    } else {
        spec.pocs.clone()
    };
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    let mut emit =
        |volume: usize, layer: u16, resolution: u8, component: usize, precinct: usize| {
            if layer < spec.layers
                && component < component_count
                && resolution <= component_levels(component)
                && seen.insert((layer, resolution, component, precinct))
            {
                order.push((layer, resolution, component, precinct, volume));
            }
        };
    let precinct_count = |component: usize, resolution: u8| {
        grid[component]
            .get(usize::from(resolution))
            .map_or(0, |(columns, rows)| (columns * rows) as usize)
    };
    // B.12.1.3: the precinct, if any, that starts at reference-grid position
    // (x, y) for this component and resolution, numbered by equation B-20.
    let precinct_at = |resolution: u8, x: u64, y: u64, component: usize| -> Option<usize> {
        let coding = &component_specs[component];
        if resolution > coding.decomposition_levels {
            return None;
        }
        let (ppx, ppy) = coding.precinct_exponents(resolution);
        let (separation_x, separation_y) = coding.separation(component);
        let rect = coding.resolution_rect(component, resolution);
        let image = coding.reference_rect();
        let (across, down) = coding.reduction(resolution);
        let starts = |position: u64,
                      origin: u64,
                      separation: u64,
                      exponent: u8,
                      reduction: u32,
                      low: u64| {
            let scale = 1_u64 << (u32::from(exponent) + reduction);
            position.is_multiple_of(separation * scale)
                || (position == origin && !low.is_multiple_of(1 << exponent))
        };
        if !starts(x, image.x0, separation_x, ppx, across, rect.x0)
            || !starts(y, image.y0, separation_y, ppy, down, rect.y0)
        {
            return None;
        }
        let index = |position: u64, separation: u64, exponent: u8, reduction: u32, low: u64| {
            (position.div_ceil(separation << reduction) >> exponent) - (low >> exponent)
        };
        let (columns, rows) = grid[component][usize::from(resolution)];
        let column = index(x, separation_x, ppx, across, rect.x0);
        let row = index(y, separation_y, ppy, down, rect.y0);
        (column < columns && row < rows).then(|| (row * columns + column) as usize)
    };
    let image = spec.reference_rect();
    let positions: Vec<(u64, u64)> = (image.y0..image.y1)
        .flat_map(|y| (image.x0..image.x1).map(move |x| (x, y)))
        .collect();
    for (volume_index, volume) in volumes.into_iter().enumerate() {
        let layers = 0..volume.layer_end.min(spec.layers);
        let resolutions = volume.resolution_start..volume.resolution_end.min(levels + 1);
        let components = usize::from(volume.component_start)
            ..usize::from(volume.component_end).min(component_count);
        match volume.progression {
            ProgressionOrder::Lrcp => {
                for layer in layers.clone() {
                    for resolution in resolutions.clone() {
                        for component in components.clone() {
                            for precinct in 0..precinct_count(component, resolution) {
                                emit(volume_index, layer, resolution, component, precinct);
                            }
                        }
                    }
                }
            }
            ProgressionOrder::Rlcp => {
                for resolution in resolutions.clone() {
                    for layer in layers.clone() {
                        for component in components.clone() {
                            for precinct in 0..precinct_count(component, resolution) {
                                emit(volume_index, layer, resolution, component, precinct);
                            }
                        }
                    }
                }
            }
            ProgressionOrder::Rpcl => {
                for resolution in resolutions.clone() {
                    for &(x, y) in &positions {
                        for component in components.clone() {
                            if let Some(precinct) = precinct_at(resolution, x, y, component) {
                                for layer in layers.clone() {
                                    emit(volume_index, layer, resolution, component, precinct);
                                }
                            }
                        }
                    }
                }
            }
            ProgressionOrder::Pcrl => {
                for &(x, y) in &positions {
                    for component in components.clone() {
                        for resolution in resolutions.clone() {
                            if let Some(precinct) = precinct_at(resolution, x, y, component) {
                                for layer in layers.clone() {
                                    emit(volume_index, layer, resolution, component, precinct);
                                }
                            }
                        }
                    }
                }
            }
            ProgressionOrder::Cprl => {
                for component in components.clone() {
                    for &(x, y) in &positions {
                        for resolution in resolutions.clone() {
                            if let Some(precinct) = precinct_at(resolution, x, y, component) {
                                for layer in layers.clone() {
                                    emit(volume_index, layer, resolution, component, precinct);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    order
}

fn progression_code(progression: ProgressionOrder) -> u8 {
    match progression {
        ProgressionOrder::Lrcp => 0,
        ProgressionOrder::Rlcp => 1,
        ProgressionOrder::Rpcl => 2,
        ProgressionOrder::Pcrl => 3,
        ProgressionOrder::Cprl => 4,
    }
}

fn push_segment(out: &mut Vec<u8>, marker: u16, payload: &[u8]) {
    out.extend_from_slice(&marker.to_be_bytes());
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(payload);
}

fn push_component_index(payload: &mut Vec<u8>, component_count: usize, index: usize) {
    if component_count < 257 {
        payload.push(index as u8);
    } else {
        payload.extend_from_slice(&(index as u16).to_be_bytes());
    }
}

fn coding_parameters(spec: &SyntheticSpec) -> Vec<u8> {
    let mut payload = vec![
        spec.decomposition
            .as_ref()
            .map_or(spec.decomposition_levels, |decomposition| {
                decomposition.field
            }),
        spec.code_block_exponents.0 - 2,
        spec.code_block_exponents.1 - 2,
        spec.code_block_style,
        match &spec.kernel {
            Some(kernel) => kernel.index,
            None => u8::from(!spec.irreversible),
        },
    ];
    if let Some(precincts) = &spec.precincts {
        payload.extend(precincts.iter().map(|(ppx, ppy)| (ppy << 4) | ppx));
    }
    payload
}

fn quantisation_payload(quantisation: &Quantisation) -> Vec<u8> {
    if !quantisation.deadzones.is_empty() {
        return extended_quantisation_payload(quantisation);
    }
    // Styles 9 and 10 of ISO/IEC 15444-2 Table A.12 hold what 1 and 2 do.
    let style = quantisation.style + if quantisation.trellis { 8 } else { 0 };
    let mut payload = vec![(quantisation.guard_bits << 5) | style];
    match quantisation.style {
        0 => payload.extend(quantisation.steps.iter().map(|(exponent, _)| exponent << 3)),
        1 => {
            let (exponent, mantissa) = quantisation.steps[0];
            payload.extend_from_slice(&((u16::from(exponent) << 11) | mantissa).to_be_bytes());
        }
        _ => {
            for (exponent, mantissa) in &quantisation.steps {
                payload.extend_from_slice(&((u16::from(*exponent) << 11) | mantissa).to_be_bytes());
            }
        }
    }
    payload
}

/// Sqcd styles 3 to 5 of ISO/IEC 15444-2 Table A.12.
fn extended_quantisation_payload(quantisation: &Quantisation) -> Vec<u8> {
    let steps = quantisation
        .steps
        .iter()
        .map(|(exponent, mantissa)| (u16::from(*exponent) << 11 | mantissa).to_be_bytes());
    let deadzones = quantisation
        .deadzones
        .iter()
        .map(|value| value.to_be_bytes());
    let (style, words): (u8, Vec<[u8; 2]>) = match (quantisation.style, deadzones.len()) {
        (1, 1) => (3, deadzones.chain(steps.take(1)).collect()),
        (2, 1) => (4, deadzones.chain(steps).collect()),
        (2, count) => {
            assert_eq!(count, quantisation.steps.len(), "one deadzone per step");
            (5, deadzones.zip(steps).flat_map(|(a, b)| [a, b]).collect())
        }
        _ => panic!("no quantisation style holds these deadzones"),
    };
    let mut payload = vec![quantisation.guard_bits << 5 | style];
    payload.extend(words.concat());
    payload
}

fn coding_style_payload(spec: &SyntheticSpec) -> Vec<u8> {
    let mut cod = vec![
        u8::from(spec.precincts.is_some()) | (u8::from(spec.sop) << 1) | (u8::from(spec.eph) << 2),
        progression_code(spec.progression),
    ];
    cod.extend_from_slice(&spec.layers.to_be_bytes());
    cod.push(u8::from(spec.component_transform));
    cod.extend_from_slice(&coding_parameters(spec));
    if let Some(start) = spec.bypass_start {
        cod[0] |= 0x20;
        cod.extend([0, start]);
    }
    cod
}

fn push_component_style(
    out: &mut Vec<u8>,
    spec: &SyntheticSpec,
    component_count: usize,
    index: usize,
) {
    let mut coc = Vec::new();
    push_component_index(&mut coc, component_count, index);
    coc.push(u8::from(spec.precincts.is_some()));
    coc.extend_from_slice(&coding_parameters(spec));
    push_segment(out, 0xff53, &coc);
}

fn push_component_styles(out: &mut Vec<u8>, spec: &SyntheticSpec, component_count: usize) {
    for index in 0..component_count {
        push_component_style(out, spec, component_count, index);
    }
}

/// A.6.3: one Maxshift RGN per declaration whose scope is `tile`.
fn push_rois(out: &mut Vec<u8>, spec: &SyntheticSpec, component_count: usize, tile: Option<u16>) {
    for roi in spec.rois.iter().filter(|roi| roi.tile == tile) {
        let mut rgn = Vec::new();
        push_component_index(&mut rgn, component_count, roi.component);
        rgn.extend_from_slice(&[0, roi.shift]);
        push_segment(out, 0xff5e, &rgn);
    }
}

fn push_poc(out: &mut Vec<u8>, volumes: &[SyntheticPoc], component_count: usize) {
    let mut poc = Vec::new();
    for volume in volumes {
        poc.push(volume.resolution_start);
        push_component_index(
            &mut poc,
            component_count,
            usize::from(volume.component_start),
        );
        poc.extend_from_slice(&volume.layer_end.to_be_bytes());
        poc.push(volume.resolution_end);
        let end = usize::from(volume.component_end);
        if component_count < 257 {
            poc.push(if end == 256 { 0 } else { end as u8 });
        } else {
            poc.extend_from_slice(&(end as u16).to_be_bytes());
        }
        poc.push(progression_code(volume.progression));
    }
    push_segment(out, 0xff5f, &poc);
}

/// Split packed packet headers into marker segments of at most `limit` bytes
/// after the index byte, each ending at a packet-header boundary. `atoms` are
/// the indivisible runs: a packet header, with any Nppm that precedes it.
/// Write `atoms` as packed packet-header segments of at most `limit` bytes
/// after Zppm or Zppt. An atom whose flag is set ends its segment.
fn push_packed_segments(out: &mut Vec<u8>, marker: u16, atoms: &[(Vec<u8>, bool)], limit: usize) {
    let mut segments: Vec<Vec<u8>> = Vec::new();
    let mut current = Vec::new();
    for (atom, split) in atoms {
        assert!(
            atom.len() <= limit,
            "packed packet header exceeds the segment limit"
        );
        if !current.is_empty() && current.len() + atom.len() > limit {
            segments.push(core::mem::take(&mut current));
        }
        current.extend_from_slice(atom);
        if *split {
            segments.push(core::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    for (index, segment) in segments.iter().enumerate() {
        let mut payload = vec![u8::try_from(index).expect("at most 256 packed segments")];
        payload.extend_from_slice(segment);
        push_segment(out, marker, &payload);
    }
}

/// One tile-part: its tile plan, index and packets.
struct TilePart {
    plan: usize,
    index: u8,
    count: u8,
    packets: Vec<(usize, SyntheticPacket)>,
}

/// Split each tile's packets into tile-parts and order them (A.4.2).
fn tile_parts(
    spec: &SyntheticSpec,
    plans: &[TilePlan],
    tile_packets: Vec<Vec<SyntheticPacket>>,
) -> Vec<TilePart> {
    let mut per_tile: Vec<Vec<TilePart>> = Vec::new();
    for (plan_index, (plan, packets)) in plans.iter().zip(tile_packets).enumerate() {
        let count = if plan.poc_segments.is_empty() {
            usize::from(spec.tile_parts.max(1))
        } else {
            plan.poc_segments.len()
        };
        let total = packets.len();
        let mut parts: Vec<TilePart> = (0..count)
            .map(|index| TilePart {
                plan: plan_index,
                index: index as u8,
                count: count as u8,
                packets: Vec::new(),
            })
            .collect();
        for (sequence, packet) in packets.into_iter().enumerate() {
            let part = if plan.poc_segments.is_empty() {
                sequence * count / total
            } else {
                packet.segment
            };
            parts[part].packets.push((sequence, packet));
        }
        per_tile.push(parts);
    }
    match spec.tile_part_order {
        SyntheticTilePartOrder::TileMajor => per_tile.into_iter().flatten().collect(),
        SyntheticTilePartOrder::Interleaved => {
            let mut queues: Vec<_> = per_tile.into_iter().map(Vec::into_iter).collect();
            let mut ordered = Vec::new();
            loop {
                let before = ordered.len();
                for queue in &mut queues {
                    ordered.extend(queue.next());
                }
                if ordered.len() == before {
                    break;
                }
            }
            ordered
        }
    }
}

fn assemble(
    spec: &SyntheticSpec,
    components: &[SyntheticComponent],
    plans: &[TilePlan],
    markers: &BTreeMap<QuantisationSource, Quantisation>,
    precinct_quantisers: &[ResolvedPrecinctQuantiser],
    tile_packets: Vec<Vec<SyntheticPacket>>,
) -> Vec<u8> {
    let component_count = components.len();
    let mut out = vec![0xff, 0x4f];

    let image = spec.reference_rect();
    let (tile_x, tile_y) = spec.tile_origin;
    let (tile_width, tile_height) = spec.nominal_tile_size();
    let ht = coding_specs(spec).any(|coding| coding.code_block_style & HT_CODE_BLOCKS != 0);
    let mut siz = Vec::new();
    let precincts = &spec.precinct_quantisers;
    let deadzones = coding_specs(spec).any(|coding| !coding.deadzones.is_empty())
        || precincts.iter().any(|entry| !entry.deadzones.is_empty());
    let trellis = coding_specs(spec).any(|coding| coding.trellis)
        || precincts.iter().any(|entry| entry.trellis);
    let decomposed = coding_specs(spec).any(|coding| coding.decomposition.is_some());
    let kernels = coding_specs(spec).any(|coding| coding.kernel.is_some());
    let extended_sot = spec.extended_sot || !spec.precinct_quantisers.is_empty();
    let extensions = u16::from(deadzones) << 1
        | u16::from(trellis) << 2
        | u16::from(decomposed) << 5
        | u16::from(kernels) << 7
        | u16::from(extended_sot) << 11;
    let block_coder = coding_specs(spec).any(|coding| coding.bypass_start.is_some());
    let part2 = if extensions == 0 && !block_coder {
        0
    } else {
        0x8000 | extensions
    };
    siz.extend_from_slice(&(u16::from(ht) << 14 | part2).to_be_bytes());
    for value in [
        image.x1 as u32,
        image.y1 as u32,
        spec.image_origin.0,
        spec.image_origin.1,
        tile_width as u32,
        tile_height as u32,
        tile_x,
        tile_y,
    ] {
        siz.extend_from_slice(&value.to_be_bytes());
    }
    siz.extend_from_slice(&(component_count as u16).to_be_bytes());
    for (index, component) in components.iter().enumerate() {
        let (separation_x, separation_y) = spec.separation(index);
        siz.push((u8::from(component.signed) << 7) | (component.bits_per_sample - 1));
        siz.extend_from_slice(&[separation_x as u8, separation_y as u8]);
    }
    push_segment(&mut out, 0xff51, &siz);
    if ht || block_coder {
        let mut capability = if ht {
            ht_capability_payload(spec)
        } else {
            vec![0; 4]
        };
        if block_coder {
            // Pcap bit 2 and Ccap2 (Table A.49), which comes first.
            capability[0] |= 0x40;
            capability.splice(4..4, [0x80, 0]);
        }
        push_segment(&mut out, 0xff50, &capability);
    }
    for (marker, payload) in &spec.decomposition_segments {
        push_segment(&mut out, *marker, payload);
    }
    push_segment(&mut out, 0xff52, &coding_style_payload(spec));
    if spec.redundant_coc {
        push_component_styles(&mut out, spec, component_count);
    }
    for (index, coding) in &spec.component_coding {
        push_component_style(&mut out, coding, component_count, *index);
    }
    push_segment(
        &mut out,
        0xff5c,
        &quantisation_payload(&markers[&QuantisationSource::MainQcd]),
    );
    for (source, marker) in markers {
        if let QuantisationSource::MainQcc(component) = source {
            let mut qcc = Vec::new();
            push_component_index(&mut qcc, component_count, *component);
            qcc.extend_from_slice(&quantisation_payload(marker));
            push_segment(&mut out, 0xff5d, &qcc);
        }
    }
    push_precinct_quantisers(&mut out, spec, precinct_quantisers, component_count, None);
    push_rois(&mut out, spec, component_count, None);
    if !spec.pocs.is_empty() {
        push_poc(&mut out, &spec.pocs, component_count);
    }

    let parts = tile_parts(spec, plans, tile_packets);
    let packed_header = |plan: &TilePlan, packet: &SyntheticPacket| {
        let mut header = packet.header.clone();
        if plan.spec.eph {
            header.extend_from_slice(&[0xff, 0x92]);
        }
        header
    };
    if spec.packet_headers == SyntheticPacketHeaders::Ppm {
        let mut atoms = Vec::new();
        for part in &parts {
            let plan = &plans[part.plan];
            let headers: Vec<Vec<u8>> = part
                .packets
                .iter()
                .map(|(_, packet)| packed_header(plan, packet))
                .collect();
            let total: usize = headers.iter().map(Vec::len).sum();
            let mut first = (total as u32).to_be_bytes().to_vec();
            let split = headers.is_empty() && spec.split_ppm_after_empty_tile_parts;
            let mut headers = headers.into_iter();
            first.extend(headers.next().unwrap_or_default());
            atoms.push((first, split));
            atoms.extend(headers.map(|header| (header, false)));
        }
        push_packed_segments(&mut out, 0xff60, &atoms, spec.packed_segment_limit);
    }

    let mut tile_part_bytes = Vec::new();
    let mut tlm = Vec::new();
    let mut plm = Vec::new();
    for part in &parts {
        let plan = &plans[part.plan];
        let tile = &plan.spec;
        let entry = plan.tile_override.map(|entry| &spec.tile_overrides[entry]);
        let mut header = Vec::new();
        if let Some(entry) = entry.filter(|_| part.index == 0) {
            for (marker, payload) in &entry.coding.decomposition_segments {
                push_segment(&mut header, *marker, payload);
            }
            if entry.cod {
                push_segment(&mut header, 0xff52, &coding_style_payload(tile));
            }
            if entry.coc {
                push_component_styles(&mut header, tile, component_count);
            }
            for (index, coding) in &entry.component_coding {
                push_component_style(&mut header, coding, component_count, *index);
            }
            let plan_index = part.plan;
            if let Some(marker) = markers.get(&QuantisationSource::TileQcd(plan_index)) {
                push_segment(&mut header, 0xff5c, &quantisation_payload(marker));
            } else if entry.qcd
                && let Some(marker) = markers.get(&QuantisationSource::TileQcc(plan_index, 0))
            {
                // Every component is overridden by a tile QCC; the tile QCD
                // repeats the first component's declaration.
                push_segment(&mut header, 0xff5c, &quantisation_payload(marker));
            }
            for component in 0..component_count {
                if let Some(marker) =
                    markers.get(&QuantisationSource::TileQcc(plan_index, component))
                {
                    let mut qcc = Vec::new();
                    push_component_index(&mut qcc, component_count, component);
                    qcc.extend_from_slice(&quantisation_payload(marker));
                    push_segment(&mut header, 0xff5d, &qcc);
                }
            }
        }
        push_precinct_quantisers(
            &mut header,
            spec,
            precinct_quantisers,
            component_count,
            Some((plan.index, part.index)),
        );
        if part.index == 0 {
            push_rois(&mut header, spec, component_count, Some(plan.index));
        }
        if let Some(entry) = entry
            && let Some(volumes) = entry.poc_segments.get(usize::from(part.index))
        {
            push_poc(&mut header, volumes, component_count);
        }
        if spec.packet_headers == SyntheticPacketHeaders::Ppt {
            let carried: Vec<&TilePart> = if !spec.ppt_in_first_tile_part {
                vec![part]
            } else if part.index == 0 {
                parts
                    .iter()
                    .filter(|other| other.plan == part.plan)
                    .collect()
            } else {
                Vec::new()
            };
            let atoms: Vec<(Vec<u8>, bool)> = carried
                .iter()
                .flat_map(|carried| &carried.packets)
                .map(|(_, packet)| (packed_header(plan, packet), false))
                .collect();
            push_packed_segments(&mut header, 0xff61, &atoms, spec.packed_segment_limit);
        }
        let lengths: Vec<u8> = part
            .packets
            .iter()
            .flat_map(|(_, packet)| {
                let mut length = packet.body.len();
                if tile.sop {
                    length += 6;
                }
                if spec.packet_headers == SyntheticPacketHeaders::InBitStream {
                    length += packed_header(plan, packet).len();
                }
                packet_length_bytes(length)
            })
            .collect();
        if matches!(
            spec.packet_lengths,
            SyntheticPacketLengths::Plt | SyntheticPacketLengths::Both
        ) {
            let mut plt = vec![0];
            plt.extend_from_slice(&lengths);
            push_segment(&mut header, 0xff58, &plt);
        }
        plm.push(u8::try_from(lengths.len()).expect("at most 255 Iplm bytes per tile-part"));
        plm.extend_from_slice(&lengths);
        let mut data = Vec::new();
        for (sequence, packet) in &part.packets {
            if tile.sop {
                data.extend_from_slice(&[0xff, 0x91, 0x00, 0x04]);
                data.extend_from_slice(&((sequence % 65_536) as u16).to_be_bytes());
            }
            if spec.packet_headers == SyntheticPacketHeaders::InBitStream {
                data.extend_from_slice(&packed_header(plan, packet));
            }
            data.extend_from_slice(&packet.body);
        }
        let sot_length = if extended_sot { 14 } else { 12 };
        let tile_part_length = (sot_length + header.len() + 2 + data.len()) as u32;
        let mut sot = Vec::new();
        sot.extend_from_slice(&plan.index.to_be_bytes());
        sot.extend_from_slice(&tile_part_length.to_be_bytes());
        let count = if spec.unspecified_tile_part_counts {
            0
        } else {
            part.count
        };
        if extended_sot {
            sot.extend_from_slice(&[0, part.index, 0, count]);
        } else {
            sot.extend_from_slice(&[part.index, count]);
        }
        tlm.extend_from_slice(&plan.index.to_be_bytes());
        tlm.extend_from_slice(&tile_part_length.to_be_bytes());
        let mut bytes = Vec::new();
        push_segment(&mut bytes, 0xff90, &sot);
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(&[0xff, 0x93]);
        bytes.extend_from_slice(&data);
        tile_part_bytes.push(bytes);
    }
    if spec.tlm {
        // Ztlm 0; Stlm with ST = 2 (16-bit Ttlm) and SP = 1 (32-bit Ptlm).
        let mut payload = vec![0, 0x60];
        payload.extend_from_slice(&tlm);
        push_segment(&mut out, 0xff55, &payload);
    }
    if matches!(
        spec.packet_lengths,
        SyntheticPacketLengths::Plm | SyntheticPacketLengths::Both
    ) {
        let mut payload = vec![0];
        payload.extend_from_slice(&plm);
        push_segment(&mut out, 0xff57, &payload);
    }
    out.extend(tile_part_bytes.into_iter().flatten());
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}

/// One Iplm or Iplt value: seven bits per byte, most significant first, with
/// the top bit set on every byte but the last (A.7.2, Table A.36).
fn packet_length_bytes(mut length: usize) -> Vec<u8> {
    let mut groups = vec![(length & 0x7f) as u8];
    length >>= 7;
    while length > 0 {
        groups.push(0x80 | (length & 0x7f) as u8);
        length >>= 7;
    }
    groups.reverse();
    groups
}
