//! Colour given by the code points of Rec. ITU-T H.273 | ISO/IEC 23091-2, and
//! its conversion to sRGB.
//!
//! Clauses, tables and operations are those of ISO/IEC 23091-2:2025 (Rec.
//! ITU-T H.273 (07/2024)). The document `docs/colour-code-points.md` lists what
//! every value does here, and the readings.
//!
//! The way to sRGB is back through the text: the samples to signals by the
//! range (operations 27 to 38), the signals to red, green and blue by the
//! matrix (39 to 87), to linear light by the transfer characteristics (Table
//! 4), and to the primaries and white of sRGB (Table 3), which are those of
//! ColourPrimaries 1. The white is adapted by the linear Bradford
//! transformation of ICC.1 E.3, which is also that of an ICC profile's
//! connection space.

use crate::*;
use alloc::format;
use emuella_j2k_icc::math::{clip_unit, encode_srgb, logarithm, power};

#[cfg(test)]
mod tests;

/// Colour given by code points of Rec. ITU-T H.273 | ISO/IEC 23091-2, as the
/// parameterised method of a colour specification box states it (`METH` 5,
/// ISO/IEC 15444-15 D.4.3 and ISO/IEC 15444-2 M.11.7.3.4).
///
/// `docs/colour-code-points.md` lists the values that are rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ColorCodePoints {
    /// ColourPrimaries.
    pub primaries: u16,
    /// TransferCharacteristics.
    pub transfer: u16,
    /// MatrixCoefficients.
    pub matrix: u16,
    /// VideoFullRangeFlag.
    pub full_range: bool,
}

impl ColorCodePoints {
    /// The colour of these values. None is checked here.
    #[must_use]
    pub const fn new(primaries: u16, transfer: u16, matrix: u16, full_range: bool) -> Self {
        Self {
            primaries,
            transfer,
            matrix,
            full_range,
        }
    }

    /// The code points of a colour specification box, whose contents after
    /// METH, PREC and APPROX are `fields` (ISO/IEC 15444-15:2019 Table D.3). The
    /// last seven bits are reserved and ignored.
    pub(crate) fn read(fields: &[u8]) -> Result<Self> {
        let Ok(fields) = <[u8; 7]>::try_from(fields) else {
            return Err(J2kError::InvalidInput {
                offset: None,
                message: "a parameterised colour specification does not hold seven bytes of code \
                          points"
                    .into(),
            });
        };
        let point = |at: usize| u16::from_be_bytes([fields[at], fields[at + 1]]);
        Ok(Self::new(
            point(0),
            point(2),
            point(4),
            fields[6] & 0x80 != 0,
        ))
    }

    /// What [`Self::read`] reads.
    pub(crate) fn fields(self) -> [u8; 7] {
        let [a, b] = self.primaries.to_be_bytes();
        let [c, d] = self.transfer.to_be_bytes();
        let [e, f] = self.matrix.to_be_bytes();
        [a, b, c, d, e, f, u8::from(self.full_range) << 7]
    }

    /// Whether the text gives each value a meaning, if only that it is not
    /// specified.
    pub(crate) fn are_defined(self) -> bool {
        matches!(self.primaries, 1 | 2 | 4..=12 | 22)
            && matches!(self.transfer, 1 | 2 | 4..=18)
            && matches!(self.matrix, 0..=2 | 4..=17)
    }
}

/// What a caller can do with colour that is refused.
const INSTEAD: &str =
    "decode the components, which are not converted, and apply the code points of the file";

fn refused(reason: impl fmt::Display) -> J2kError {
    unsupported(
        UnsupportedFeature::ColorModel,
        format!("{reason}; {INSTEAD}"),
    )
}

/// The refusal of `value`, which stands for no function.
fn undefined(name: &str, value: u16) -> J2kError {
    if value == 2 {
        refused(format_args!(
            "{name} 2 is unspecified in Rec. ITU-T H.273, so the file does not state its colour"
        ))
    } else {
        refused(format_args!(
            "{name} {value} is reserved in Rec. ITU-T H.273"
        ))
    }
}

type Matrix = [[f64; 3]; 3];

/// The x and y of red, green, blue and white (Table 3).
type Chromaticities = [[f64; 2]; 4];

const D65: [f64; 2] = [0.3127, 0.3290];
const ILLUMINANT_C: [f64; 2] = [0.310, 0.316];

fn chromaticities(primaries: u16) -> Result<Chromaticities> {
    Ok(match primaries {
        1 => [[0.640, 0.330], [0.300, 0.600], [0.150, 0.060], D65],
        4 => [[0.67, 0.33], [0.21, 0.71], [0.14, 0.08], ILLUMINANT_C],
        5 => [[0.64, 0.33], [0.29, 0.60], [0.15, 0.06], D65],
        6 | 7 => [[0.630, 0.340], [0.310, 0.595], [0.155, 0.070], D65],
        8 => [[0.681, 0.319], [0.243, 0.692], [0.145, 0.049], ILLUMINANT_C],
        9 => [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046], D65],
        10 => [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0], [1.0 / 3.0, 1.0 / 3.0]],
        11 => [
            [0.680, 0.320],
            [0.265, 0.690],
            [0.150, 0.060],
            [0.314, 0.351],
        ],
        12 => [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060], D65],
        22 => [[0.630, 0.340], [0.295, 0.605], [0.155, 0.077], D65],
        other => return Err(undefined("ColourPrimaries", other)),
    })
}

/// X, Y and Z of a chromaticity whose Y is `luminance` times its y.
fn xyz([x, y]: [f64; 2]) -> [f64; 3] {
    [x, y, 1.0 - x - y]
}

/// X, Y and Z of a white whose Y is 1.
fn white(chromaticity: [f64; 2]) -> [f64; 3] {
    xyz(chromaticity).map(|value| value / chromaticity[1])
}

fn transposed(m: Matrix) -> Matrix {
    core::array::from_fn(|row| core::array::from_fn(|column| m[column][row]))
}

fn applied(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

fn product(a: &Matrix, b: Matrix) -> Matrix {
    transposed(transposed(b).map(|column| applied(a, column)))
}

/// The inverse, by cofactors. None of the matrices here is singular.
fn inverse(m: &Matrix) -> Matrix {
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let columns = [cross(m[1], m[2]), cross(m[2], m[0]), cross(m[0], m[1])];
    let determinant = m[0][0] * columns[0][0] + m[0][1] * columns[0][1] + m[0][2] * columns[0][2];
    transposed(columns).map(|row| row.map(|value| value / determinant))
}

fn parts_of_4096(m: [[i16; 3]; 3]) -> Matrix {
    m.map(|row| row.map(|value| f64::from(value) / 4096.0))
}

/// X, Y and Z of red, green and blue, where white is 1, 1, 1 and has a Y of 1.
/// The row of Y has the constants of operations 39 and 40.
fn to_xyz(points: &Chromaticities) -> Matrix {
    let columns = transposed([xyz(points[0]), xyz(points[1]), xyz(points[2])]);
    let scales = applied(&inverse(&columns), white(points[3]));
    columns.map(|row| core::array::from_fn(|index| row[index] * scales[index]))
}

/// The cone responses of the linear Bradford transformation (ICC.1 Equation
/// E.1).
const BRADFORD: Matrix = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

/// Linear sRGB of linear light in the primaries `from`.
fn to_linear_srgb(from: &Chromaticities) -> Result<Matrix> {
    let srgb = chromaticities(1)?;
    let source = applied(&BRADFORD, white(from[3]));
    let target = applied(&BRADFORD, white(srgb[3]));
    let mut cones = product(&BRADFORD, to_xyz(from));
    for (row, (target, source)) in cones.iter_mut().zip(target.into_iter().zip(source)) {
        *row = row.map(|value| value * (target / source));
    }
    let adapted = product(&inverse(&BRADFORD), cones);
    Ok(product(&inverse(&to_xyz(&srgb)), adapted))
}

/// A function of Table 4 between linear light and a signal.
#[derive(Clone, Copy)]
enum Transfer {
    /// Straight below `start` and a power above it.
    Pieces(Pieces),
    /// The gamma of the assumed display.
    Gamma(f64),
    Linear,
    /// The light of a signal of 1 over the least that has a signal, in decades.
    Logarithmic(f64),
    /// A power of 2.6 whose signal of 1 is 52.37 candelas per square metre,
    /// where a light of 1 is 48.
    Cinema,
}

/// `alpha * light^exponent - (alpha - 1)` from `start`, and `slope * light`
/// below.
#[derive(Clone, Copy)]
struct Pieces {
    slope: f64,
    exponent: f64,
    /// The beta of the text.
    start: f64,
    below: Below,
}

/// What a signal below 0 is.
#[derive(Clone, Copy, PartialEq)]
enum Below {
    /// There is none, nor one above 1.
    Nothing,
    /// The function of the magnitude.
    Mirrored,
    /// The function of four times the magnitude, over four, to a light of
    /// -0.25. The greatest light is 1.33.
    Quarter,
}

/// Where the curve of a power of 0.45 meets a line of slope 4.5 with the same
/// value and slope.
const START_709: f64 = 0.018_053_968_510_807_807;
/// The same for a line of slope 4.
const START_240: f64 = 0.022_821_585_529_445_02;
/// The same for a power of 1 / 2.4 and a line of slope 12.92.
const START_SRGB: f64 = 0.003_041_282_560_127_521;

impl Pieces {
    /// The alpha for which both pieces have one value and slope at the start.
    fn alpha(&self) -> f64 {
        1.0 + self.slope * self.start * (1.0 / self.exponent - 1.0)
    }

    fn signal(&self, light: f64) -> f64 {
        if light < self.start {
            self.slope * light
        } else {
            let alpha = self.alpha();
            alpha * power(light, self.exponent) - (alpha - 1.0)
        }
    }

    /// The light of a signal that is not below 0.
    fn light(&self, signal: f64) -> f64 {
        if signal < self.slope * self.start {
            signal / self.slope
        } else {
            let alpha = self.alpha();
            power((signal + (alpha - 1.0)) / alpha, 1.0 / self.exponent)
        }
    }
}

impl Transfer {
    /// `identity` is whether MatrixCoefficients is 0, which value 13 looks at.
    fn new(value: u16, identity: bool) -> Result<Self> {
        let of = |slope, exponent, start, below| {
            Self::Pieces(Pieces {
                slope,
                exponent,
                start,
                below,
            })
        };
        Ok(match value {
            1 | 6 | 14 | 15 => of(4.5, 0.45, START_709, Below::Nothing),
            4 => Self::Gamma(2.2),
            5 => Self::Gamma(2.8),
            7 => of(4.0, 0.45, START_240, Below::Nothing),
            8 => Self::Linear,
            9 => Self::Logarithmic(2.0),
            10 => Self::Logarithmic(2.5),
            11 => of(4.5, 0.45, START_709, Below::Mirrored),
            12 => of(4.5, 0.45, START_709, Below::Quarter),
            13 if identity => of(12.92, 1.0 / 2.4, START_SRGB, Below::Nothing),
            13 => of(12.92, 1.0 / 2.4, START_SRGB, Below::Mirrored),
            16 => {
                return Err(refused(
                    "TransferCharacteristics 16 (PQ) states light up to 10 000 candelas per square \
                     metre, and no text at hand maps it to the range of sRGB",
                ));
            }
            17 => Self::Cinema,
            18 => {
                return Err(refused(
                    "TransferCharacteristics 18 (HLG) states the light of a scene of high dynamic \
                     range, and no text at hand maps it to the range of sRGB",
                ));
            }
            other => return Err(undefined("TransferCharacteristics", other)),
        })
    }

    /// The signal of `light` from 0 to 1.
    fn signal(&self, light: f64) -> f64 {
        match self {
            Self::Pieces(pieces) => pieces.signal(light),
            Self::Gamma(gamma) => power(light, 1.0 / gamma),
            Self::Linear => light,
            Self::Logarithmic(decades) => {
                if light > 0.0 {
                    let decade = core::f64::consts::LN_10;
                    clip_unit(1.0 + logarithm(light) / decade / decades)
                } else {
                    0.0
                }
            }
            Self::Cinema => power(light * (48.0 / 52.37), 1.0 / 2.6),
        }
    }

    /// `signal` clipped to the signals that the function gives.
    fn clipped(&self, signal: f64) -> f64 {
        match self {
            Self::Pieces(pieces) => match pieces.below {
                Below::Nothing => clip_unit(signal),
                Below::Mirrored => signal,
                Below::Quarter => signal.max(-0.25).min(pieces.signal(1.33)),
            },
            _ => clip_unit(signal),
        }
    }

    /// The light of `signal`.
    fn light(&self, signal: f64) -> f64 {
        let signal = self.clipped(signal);
        match self {
            Self::Pieces(pieces) if signal < 0.0 => {
                let scale = if pieces.below == Below::Quarter {
                    4.0
                } else {
                    1.0
                };
                -pieces.light(-signal * scale) / scale
            }
            Self::Pieces(pieces) => pieces.light(signal),
            Self::Gamma(gamma) => power(signal, *gamma),
            Self::Linear => signal,
            // Every light below the least has the signal 0, as black has. What
            // the matrix leaves of 0 by its rounding is below a step of any
            // depth.
            Self::Logarithmic(_) if signal < 1e-12 => 0.0,
            Self::Logarithmic(decades) => power(10.0, decades * (signal - 1.0)),
            Self::Cinema => power(signal, 2.6) * (52.37 / 48.0),
        }
    }
}

/// What MatrixCoefficients makes of the red, green and blue signals.
#[derive(Clone, Copy)]
enum Coefficients {
    Identity,
    /// Luma, with the differences of blue and red from it (operations 45 to
    /// 47), by the constants of red and blue.
    Differences([f64; 2]),
    /// The same from the signal of the luminance (operations 66 to 75).
    ConstantLuminance([f64; 2]),
    /// By integers. The number is how many bits fewer than luma red, green and
    /// blue have, or `None` where the depth of chroma says which operations
    /// apply.
    YCgCo(Option<u8>),
    /// Signals of cone responses: these from the signals of the channels
    /// (operations 79 to 81), and red, green and blue from their light (14 to
    /// 16).
    Cones([Matrix; 2]),
}

impl Coefficients {
    fn new(value: u16, points: &Chromaticities) -> Result<Self> {
        let derived = || {
            let [_, luminance, _] = to_xyz(points);
            [luminance[0], luminance[2]]
        };
        Ok(match value {
            0 => Self::Identity,
            1 => Self::Differences([0.2126, 0.0722]),
            4 => Self::Differences([0.30, 0.11]),
            5 | 6 => Self::Differences([0.299, 0.114]),
            7 => Self::Differences([0.212, 0.087]),
            8 => Self::YCgCo(None),
            9 => Self::Differences([0.2627, 0.0593]),
            10 => Self::ConstantLuminance([0.2627, 0.0593]),
            11 => {
                return Err(refused(
                    "MatrixCoefficients 11 (Y'D'ZD'X) cannot be undone, as the operation that \
                     Rec. ITU-T H.273 (07/2024) prints for D'X does not use X",
                ));
            }
            12 => Self::Differences(derived()),
            13 => Self::ConstantLuminance(derived()),
            14 => Self::Cones([
                inverse(&parts_of_4096([
                    [2048, 2048, 0],
                    [6610, -13613, 7003],
                    [17933, -17390, -543],
                ])),
                inverse(&parts_of_4096([
                    [1688, 2146, 262],
                    [683, 2951, 462],
                    [99, 309, 3688],
                ])),
            ]),
            15 => {
                return Err(refused(
                    "MatrixCoefficients 15 (IPT-C2) has no samples in Rec. ITU-T H.273 (07/2024), \
                     which gives the operations of its signals and leaves it out of those that make \
                     integers of them",
                ));
            }
            16 => Self::YCgCo(Some(2)),
            17 => Self::YCgCo(Some(1)),
            other => return Err(undefined("MatrixCoefficients", other)),
        })
    }

    /// Whether the second and third channels are differences, which have a
    /// middle value where there is no colour.
    fn has_chroma(&self) -> bool {
        !matches!(self, Self::Identity)
    }
}

/// A colour that can be rendered, for samples of any format.
pub(crate) struct Colour {
    coefficients: Coefficients,
    transfer: Transfer,
    full_range: bool,
    /// From linear light.
    to_linear_srgb: Matrix,
    /// Whether the signals of red, green and blue are those of sRGB.
    is_srgb: bool,
}

/// The samples of a channel.
#[derive(Clone, Copy)]
pub(crate) struct Channel {
    pub(crate) bits: u8,
    pub(crate) signed: bool,
    pub(crate) integer: bool,
    /// The nominal maximum.
    pub(crate) maximum: f64,
}

impl Colour {
    /// The colour of `points`, or a refusal that names the value.
    pub(crate) fn new(points: ColorCodePoints) -> Result<Self> {
        let chromaticities = chromaticities(points.primaries)?;
        let transfer = Transfer::new(points.transfer, points.matrix == 0)?;
        Ok(Self {
            coefficients: Coefficients::new(points.matrix, &chromaticities)?,
            transfer,
            full_range: points.full_range,
            to_linear_srgb: to_linear_srgb(&chromaticities)?,
            is_srgb: (points.primaries, points.transfer) == (1, 13),
        })
    }

    /// The conversion of `channels`, in the order of the colours: red, green
    /// and blue, or the first of the signals and the two differences.
    pub(crate) fn conversion(self, channels: [Channel; 3]) -> Result<Conversion> {
        let samples = match self.coefficients {
            Coefficients::YCgCo(fewer) => self.integers(channels, fewer)?,
            _ => self.signals(channels)?,
        };
        Ok(Conversion {
            colour: self,
            samples,
        })
    }

    /// Operations 27 to 38 solved for the signals.
    fn signals(&self, channels: [Channel; 3]) -> Result<Samples> {
        let chroma = self.coefficients.has_chroma();
        let bits = channels.map(|channel| channel.bits);
        if !chroma && !self.full_range && bits.iter().any(|&one| one != bits[0]) {
            return Err(refused(
                "MatrixCoefficients 0 with VideoFullRangeFlag 0 has one bit depth for red, green \
                 and blue, and the channels have several",
            ));
        }
        let mut scales = [Scale::default(); 3];
        for (index, (scale, channel)) in scales.iter_mut().zip(channels).enumerate() {
            *scale = self.scale(channel, chroma && index != 0)?;
        }
        Ok(Samples::Signals(scales))
    }

    fn scale(&self, channel: Channel, chroma: bool) -> Result<Scale> {
        if self.full_range && !chroma {
            // Whatever the depth, the greatest sample is a signal of 1.
            return Ok(Scale {
                step: 1.0,
                offset: 0.0,
                range: channel.maximum,
            });
        }
        depth_of_integers(&channel, chroma)?;
        let middle = middle_of_signed(&channel);
        if self.full_range {
            return Ok(Scale {
                step: 1.0,
                offset: half(channel.bits) - middle,
                range: restricted_icc::maximum(channel.bits),
            });
        }
        refuse_narrow_below_eight(channel.bits)?;
        // Sixteen parts of 2^8 are black, and 128 no colour.
        let step = half(channel.bits - 7);
        let (offset, range) = if chroma {
            (128.0, 224.0)
        } else {
            (16.0, 219.0)
        };
        Ok(Scale {
            step,
            offset: offset - middle / step,
            range,
        })
    }

    /// Which of the operations 54 to 57 and 62 to 65 undo YCgCo.
    fn integers(&self, channels: [Channel; 3], fewer: Option<u8>) -> Result<Samples> {
        for (index, channel) in channels.iter().enumerate() {
            depth_of_integers(channel, index != 0)?;
        }
        let [luma, first, second] = channels.map(|channel| channel.bits);
        if first != second {
            return Err(refused(
                "MatrixCoefficients 8, 16 and 17 (YCgCo) have one bit depth for both differences, \
                 and the channels have two",
            ));
        }
        let (lifted, fewer) = match fewer {
            Some(fewer) => (true, fewer),
            None if first == luma => (false, 0),
            None if first == luma + 1 => (true, 0),
            None => {
                return Err(refused(
                    "MatrixCoefficients 8 (YCgCo) has differences of the bit depth of luma or of \
                     one bit more, and the channels have neither",
                ));
            }
        };
        let Some(depth) = luma.checked_sub(fewer).filter(|&depth| depth != 0) else {
            return Err(refused(
                "MatrixCoefficients 16 and 17 (YCgCo-Re and YCgCo-Ro) leave no bits for red, green \
                 and blue in luma of so few",
            ));
        };
        let scale = if self.full_range {
            Scale {
                step: 1.0,
                offset: 0.0,
                range: restricted_icc::maximum(depth),
            }
        } else {
            refuse_narrow_below_eight(depth)?;
            Scale {
                step: half(depth - 7),
                offset: 16.0,
                range: 219.0,
            }
        };
        Ok(Samples::Integers {
            lifted,
            middles: [first, second].map(|bits| 1_i64 << (bits - 1)),
            signed: [channels[1].signed, channels[2].signed],
            maximum: (1_i64 << depth) - 1,
            scale,
        })
    }
}

/// Refuse a channel whose samples are not integers of a bit depth, which the
/// operations need. Signed ones have a meaning for a difference only.
fn depth_of_integers(channel: &Channel, chroma: bool) -> Result<()> {
    if !channel.integer {
        return Err(refused(
            "the operations of these code points need the bit depth of integers, and a channel has \
             fixed-point or floating-point samples",
        ));
    }
    if channel.signed && !chroma {
        return Err(refused(
            "the operations of these code points have no signed samples but for a difference, and a \
             channel of another signal is signed",
        ));
    }
    Ok(())
}

fn refuse_narrow_below_eight(bits: u8) -> Result<()> {
    if bits < 8 {
        return Err(refused(
            "VideoFullRangeFlag 0 has operations for 8 bits or more only, and a signal has fewer",
        ));
    }
    Ok(())
}

/// Two to the power of `bits - 1`.
fn half(bits: u8) -> f64 {
    (1_u64 << (bits - 1)) as f64
}

/// What to add to a signed difference, whose 0 is no colour (ISO/IEC 15444-2
/// M.11.7.2).
fn middle_of_signed(channel: &Channel) -> f64 {
    if channel.signed {
        half(channel.bits)
    } else {
        0.0
    }
}

/// A signal is a sample over `step`, less `offset`, over `range`.
#[derive(Clone, Copy, Default)]
struct Scale {
    step: f64,
    offset: f64,
    range: f64,
}

impl Scale {
    fn signal(&self, sample: f64) -> f64 {
        (sample / self.step - self.offset) / self.range
    }
}

enum Samples {
    /// Each sample is a signal.
    Signals([Scale; 3]),
    /// YCgCo, whose integers give those of red, green and blue.
    Integers {
        /// Whether by operations 62 to 65, and not 54 to 57.
        lifted: bool,
        middles: [i64; 2],
        signed: [bool; 2],
        /// The greatest red, green or blue.
        maximum: i64,
        scale: Scale,
    },
}

/// The conversion of the samples of three channels to sRGB.
pub(crate) struct Conversion {
    colour: Colour,
    samples: Samples,
}

impl Conversion {
    /// Whether two of the channels are differences, which a file may sample
    /// more coarsely.
    pub(crate) fn has_chroma(&self) -> bool {
        self.colour.coefficients.has_chroma()
    }

    /// Red, green and blue of sRGB, from 0 to 1, of the samples of a pixel.
    pub(crate) fn convert(&self, samples: [f64; 3]) -> [f64; 3] {
        let signals = match &self.samples {
            Samples::Signals(scales) => {
                core::array::from_fn(|index| scales[index].signal(samples[index]))
            }
            Samples::Integers {
                lifted,
                middles,
                signed,
                maximum,
                scale,
            } => {
                let difference = |index: usize| {
                    let sample = samples[index + 1] as i64;
                    if signed[index] {
                        sample
                    } else {
                        sample - middles[index]
                    }
                };
                let differences = [difference(0), difference(1)];
                red_green_blue(samples[0] as i64, differences, *lifted, *maximum)
                    .map(|value| scale.signal(value as f64))
            }
        };
        self.colour.srgb(signals)
    }
}

/// Operations 54 to 57, or 62 to 65 of YCgCo that is `lifted`, from luma and
/// the differences of green and orange to red, green and blue of 0 to
/// `maximum`.
fn red_green_blue(luma: i64, [green, orange]: [i64; 2], lifted: bool, maximum: i64) -> [i64; 3] {
    let clip = |value: i64| value.clamp(0, maximum);
    if lifted {
        let middle = luma - (green >> 1);
        // Red is taken from the blue that is clipped already.
        let blue = clip(middle - (orange >> 1));
        [clip(blue + orange), clip(middle + green), blue]
    } else {
        let middle = luma - green;
        [middle + orange, luma + green, middle - orange].map(clip)
    }
}

impl Colour {
    /// Red, green and blue of sRGB, from 0 to 1, of the signals of the three
    /// channels.
    fn srgb(&self, signals: [f64; 3]) -> [f64; 3] {
        let linear = match self.coefficients {
            Coefficients::Identity | Coefficients::YCgCo(_) => return self.of_rgb(signals),
            Coefficients::Differences([red, blue]) => {
                let [y, pb, pr] = signals;
                let r = y + 2.0 * (1.0 - red) * pr;
                let b = y + 2.0 * (1.0 - blue) * pb;
                let g = (y - red * r - blue * b) / (1.0 - red - blue);
                return self.of_rgb([r, g, b]);
            }
            Coefficients::ConstantLuminance([red, blue]) => {
                let y = self.transfer.clipped(signals[0]);
                let of = |difference: f64, constant: f64| {
                    let greatest = if difference > 0.0 {
                        1.0 - self.transfer.signal(constant)
                    } else {
                        self.transfer.signal(1.0 - constant)
                    };
                    self.transfer.light(y + 2.0 * greatest * difference)
                };
                let (b, r) = (of(signals[1], blue), of(signals[2], red));
                let luminance = self.transfer.light(y);
                let g = (luminance - red * r - blue * b) / (1.0 - red - blue);
                [r, g, b]
            }
            Coefficients::Cones([cones, rgb]) => {
                let light = applied(&cones, signals).map(|signal| self.transfer.light(signal));
                applied(&rgb, light)
            }
        };
        self.of_linear(linear)
    }

    fn of_rgb(&self, signals: [f64; 3]) -> [f64; 3] {
        if self.is_srgb {
            return signals.map(clip_unit);
        }
        self.of_linear(signals.map(|signal| self.transfer.light(signal)))
    }

    fn of_linear(&self, linear: [f64; 3]) -> [f64; 3] {
        applied(&self.to_linear_srgb, linear).map(encode_srgb)
    }
}
