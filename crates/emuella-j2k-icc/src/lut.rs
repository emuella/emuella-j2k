//! Lookup-table transforms from device values to the PCS: lut16Type
//! (ICC.1:2010 10.8), lut8Type (10.9) and lutAToBType (10.10). Version 2 has
//! the first two (ICC.1:2001-04 6.5.7 and 6.5.8, PDF pages 53 to 59).

use alloc::vec::Vec;

use crate::curve::Curve;
use crate::element::{fixed_value, s15_fixed16_at, type_signature, u16_at, u32_at};
use crate::error::{Error, Result, UnsupportedFeature, malformed, truncated, unsupported};
use crate::math::clip_unit;

/// The most input channels that a data colour space has (Table 19).
const MOST_INPUTS: usize = 15;
/// The components of a PCS colour, and so the output channels of every
/// transform here.
const OUTPUTS: usize = 3;

/// The element type of a [`Lut`], which decides how its output encodes a PCS
/// colour.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LutType {
    /// lut8Type. L\*a\*b\* has the 8-bit encoding of ICC.1:2010 6.3.4.2, and
    /// 10.9 leaves an XYZ encoding undefined.
    Lut8,
    /// lut16Type. L\*a\*b\* has the legacy encoding of ICC.1:2010 10.8, and
    /// XYZ the 16-bit encoding of 6.3.4.2.
    Lut16,
    /// lutAToBType. Both have the encodings of ICC.1:2010 6.3.4.2.
    LutAToB,
}

/// A lookup-table transform from device values to encoded PCS values, as an
/// AToB0Tag, AToB1Tag or AToB2Tag holds it.
///
/// It borrows its multidimensional table from the element.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut<'a> {
    lut_type: LutType,
    inputs: usize,
    /// The matrix of a lut8Type or lut16Type, unless it is the identity.
    input_matrix: Option<Matrix>,
    /// The input tables or "A" curves, one for each input, and the table they
    /// lead to.
    grid: Option<(Vec<Curve>, Grid<'a, OUTPUTS>)>,
    /// The "M" curves and the matrix they lead to.
    matrix: Option<([Curve; OUTPUTS], Matrix)>,
    /// The output tables or "B" curves.
    output: [Curve; OUTPUTS],
}

impl<'a> Lut<'a> {
    /// Read a whole lut8Type, lut16Type or lutAToBType element, as a tag from
    /// device values to the PCS holds it.
    ///
    /// The matrix of a lut8Type or lut16Type must be the identity. Only
    /// [`Profile::transform`](crate::Profile::transform) reads another, in a
    /// version 2 profile of XYZ data.
    ///
    /// # Errors
    ///
    /// Any [`Error`] except [`Error::MissingTag`]. An element without exactly
    /// three output channels is [`UnsupportedFeature::LookupTable`].
    pub fn parse(element: &'a [u8]) -> Result<Self> {
        Self::read(element, false)
    }

    /// Read an element as [`parse`](Self::parse) does, but for data in XYZ
    /// when `xyz_data`, to which any matrix applies.
    pub(crate) fn read(element: &'a [u8], xyz_data: bool) -> Result<Self> {
        let lut_type = match &type_signature(element)? {
            b"mft1" => LutType::Lut8,
            b"mft2" => LutType::Lut16,
            b"mAB " => LutType::LutAToB,
            _ => {
                return Err(malformed(
                    "a lookup table is not lut8Type, lut16Type or lutAToBType",
                ));
            }
        };
        let [inputs, outputs, last @ ..] = *bytes_at::<4>(element, 8)?;
        let inputs = usize::from(inputs);
        if !(1..=MOST_INPUTS).contains(&inputs) {
            return Err(malformed("a lookup table does not have 1 to 15 inputs"));
        }
        if usize::from(outputs) != OUTPUTS {
            return Err(unsupported(
                UnsupportedFeature::LookupTable,
                "a lookup table does not have the three outputs of a PCS colour",
            ));
        }
        match lut_type {
            LutType::Lut8 | LutType::Lut16 => {
                let table = multi_function(element, lut_type, inputs, last, xyz_data)?;
                Ok(Self {
                    lut_type,
                    inputs,
                    input_matrix: table.matrix,
                    grid: Some((table.input, table.grid)),
                    matrix: None,
                    output: table.output,
                })
            }
            LutType::LutAToB => a_to_b(element, inputs, last),
        }
    }

    /// The element's type.
    #[must_use]
    pub const fn lut_type(&self) -> LutType {
        self.lut_type
    }

    /// The number of input channels, 1 to 15.
    #[must_use]
    pub const fn inputs(&self) -> usize {
        self.inputs
    }

    /// The three encoded PCS values for `device`, or `None` unless `device`
    /// holds [`inputs`](Self::inputs) values.
    ///
    /// Device values are 0 to 1, in the channel order of ICC.1:2010 Table 38,
    /// and each is treated as [`Curve::evaluate`] treats its argument. The
    /// results are 0 to 1, the range of an encoding's integers, and
    /// [`lut_type`](Self::lut_type) decides which encoding that is.
    ///
    /// With a multidimensional table this reads up to two to the power
    /// `inputs` grid points: 16 for CMYK, and 32,768 for 15 channels.
    #[must_use]
    pub fn evaluate(&self, device: &[f64]) -> Option<[f64; OUTPUTS]> {
        if device.len() != self.inputs {
            return None;
        }
        let transformed;
        let device = match &self.input_matrix {
            // The matrix is linear and gives values in the encoding that it
            // takes, so it applies alike to parts of the encoding's range.
            Some(matrix) => {
                transformed = matrix.evaluate(device.as_array()?.map(clip_unit));
                &transformed
            }
            None => device,
        };
        let mut values = match &self.grid {
            Some((curves, grid)) => grid.evaluate(curves, device),
            None => *device.as_array()?,
        };
        if let Some((curves, matrix)) = &self.matrix {
            values = matrix.evaluate(evaluate_each(curves, values));
        }
        Some(evaluate_each(&self.output, values))
    }
}

pub(crate) fn evaluate_each<const N: usize>(curves: &[Curve; N], values: [f64; N]) -> [f64; N] {
    core::array::from_fn(|channel| curves[channel].evaluate(values[channel]))
}

/// The matrix of a lutAToBType (10.10.5) or lutBToAType (10.11.3), or that of
/// a lut8Type or lut16Type, which has no offsets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Matrix {
    rows: [[f64; 3]; OUTPUTS],
    offsets: [f64; OUTPUTS],
}

impl Matrix {
    /// The result is not clipped: the curves or input tables that follow clip
    /// their arguments, to the range that 10.10.5 and 10.11.3 require of the
    /// former.
    pub(crate) fn evaluate(&self, [x, y, z]: [f64; 3]) -> [f64; OUTPUTS] {
        core::array::from_fn(|index| {
            let [a, b, c] = self.rows[index];
            a * x + b * y + c * z + self.offsets[index]
        })
    }
}

/// A multidimensional table (CLUT) of `N` outputs. The first channel's grid
/// position varies least rapidly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Grid<'a, const N: usize> {
    /// The grid points of each dimension, at least two for each input.
    sizes: [u8; MOST_INPUTS],
    values: Values<'a, N>,
}

/// The output values of each grid point.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Values<'a, const N: usize> {
    Bytes(&'a [[u8; N]]),
    Words(&'a [[[u8; 2]; N]]),
}

/// Where a colour lies along one dimension of a grid.
#[derive(Clone, Copy, Default)]
struct Place {
    size: usize,
    /// The grid point at or below the colour.
    index: usize,
    /// The distance beyond it as a part of the grid's spacing, below 1. It is
    /// zero at the last grid point.
    fraction: f64,
}

impl<'a, const N: usize> Grid<'a, N> {
    /// The grid that starts `data` with `sizes[..inputs]` grid points and
    /// `width` bytes a value, and its length in bytes.
    fn read(
        data: &'a [u8],
        sizes: [u8; MOST_INPUTS],
        inputs: usize,
        width: usize,
    ) -> Result<(Self, usize)> {
        if sizes[..inputs].iter().any(|size| *size < 2) {
            return Err(malformed(
                "a lookup table dimension has fewer than two grid points",
            ));
        }
        let short = || truncated("a lookup table ends within its grid points");
        let length = sizes[..inputs]
            .iter()
            .try_fold(N * width, |length, size| {
                length.checked_mul(usize::from(*size))
            })
            .ok_or_else(short)?;
        let data = data.get(..length).ok_or_else(short)?;
        let values = if width == 1 {
            Values::Bytes(data.as_chunks().0)
        } else {
            Values::Words(data.as_chunks().0.as_chunks().0)
        };
        Ok((Self { sizes, values }, length))
    }

    /// The outputs, 0 to 1, for the results of `curves` at `input`.
    pub(crate) fn evaluate(&self, curves: &[Curve], input: &[f64]) -> [f64; N] {
        let mut places = [Place::default(); MOST_INPUTS];
        for (((place, size), curve), value) in
            places.iter_mut().zip(self.sizes).zip(curves).zip(input)
        {
            let size = usize::from(size);
            let position = curve.evaluate(*value) * (size - 1) as f64;
            // The position is non-negative, so truncation floors it.
            let index = position as usize;
            *place = Place {
                size,
                index,
                fraction: position - index as f64,
            };
        }
        let most = match self.values {
            Values::Bytes(_) => 255.0,
            Values::Words(_) => 65535.0,
        };
        self.interpolate(&places[..curves.len()], 0)
            .map(|value| value / most)
    }

    /// Multilinear interpolation over the dimensions of `places`, among the
    /// grid points whose indices in the earlier dimensions combine to `point`.
    /// It recurses once for each dimension.
    fn interpolate(&self, places: &[Place], point: usize) -> [f64; N] {
        let Some((place, rest)) = places.split_first() else {
            return self.values.at(point);
        };
        let point = point * place.size + place.index;
        let low = self.interpolate(rest, point);
        // This also keeps the next grid point inside the grid.
        if place.fraction == 0.0 {
            return low;
        }
        let high = self.interpolate(rest, point + 1);
        core::array::from_fn(|output| low[output] + place.fraction * (high[output] - low[output]))
    }
}

impl<const N: usize> Values<'_, N> {
    fn at(&self, point: usize) -> [f64; N] {
        match self {
            Self::Bytes(points) => points[point].map(f64::from),
            Self::Words(points) => points[point].map(|word| f64::from(u16::from_be_bytes(word))),
        }
    }
}

/// The contents of a lut8Type or lut16Type element of `N` outputs, in the order
/// that they apply.
pub(crate) struct MultiFunction<'a, const N: usize> {
    /// The matrix, unless it is the identity.
    pub(crate) matrix: Option<Matrix>,
    pub(crate) input: Vec<Curve>,
    pub(crate) grid: Grid<'a, N>,
    pub(crate) output: [Curve; N],
}

/// Read a lut8Type or lut16Type element (Tables 41 and 37). The last argument
/// but one holds the grid points of every dimension and a reserved byte. Only
/// with `xyz_input` may the matrix be other than the identity.
pub(crate) fn multi_function<const N: usize>(
    element: &[u8],
    lut_type: LutType,
    inputs: usize,
    [size, reserved]: [u8; 2],
    xyz_input: bool,
) -> Result<MultiFunction<'_, N>> {
    const MATRIX: usize = 12;
    const IDENTITY: [i32; 9] = [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x1_0000];
    let short = || truncated("a lookup table ends within its header or tables");
    if reserved != 0 {
        return Err(malformed("a lookup table's reserved byte 11 is not zero"));
    }
    let mut entries = [0; 9];
    for (index, entry) in entries.iter_mut().enumerate() {
        *entry = s15_fixed16_at(element, MATRIX + 4 * index).ok_or_else(short)?;
        // The matrix is the identity unless the input is PCSXYZ, and the input
        // of a tag from device values to the PCS never is. ICC.1:2001-04 (PDF
        // pages 55 and 58) permits one for any input in XYZ.
        if !xyz_input && *entry != IDENTITY[index] {
            return Err(malformed(
                "a lookup table whose input is not XYZ has a matrix other than the identity",
            ));
        }
    }
    let matrix = (entries != IDENTITY).then(|| {
        let [a, b, c, d, e, f, g, h, i] = entries.map(fixed_value);
        Matrix {
            rows: [[a, b, c], [d, e, f], [g, h, i]],
            offsets: [0.0; OUTPUTS],
        }
    });
    let (width, entries, tables) = if lut_type == LutType::Lut8 {
        (1, [256, 256], 48)
    } else {
        let entries = [
            u16_at(element, 48).ok_or_else(short)?,
            u16_at(element, 50).ok_or_else(short)?,
        ];
        if entries.iter().any(|count| !(2..=4096).contains(count)) {
            return Err(malformed(
                "a lut16Type input or output table does not have 2 to 4096 entries",
            ));
        }
        (2, entries.map(usize::from), 52)
    };
    let [input_length, output_length] = entries.map(|count| count * width);
    let start = tables + input_length * inputs;
    let input_tables = element.get(tables..start).ok_or_else(short)?;
    let (grid, length) = Grid::read(&element[start..], [size; MOST_INPUTS], inputs, width)?;
    let output_tables = &element[start + length..];
    if output_tables.len() < output_length * N {
        return Err(short());
    }
    if output_tables.len() > output_length * N {
        return Err(malformed("a lookup table is longer than its contents"));
    }
    let table = |bytes: &[u8]| {
        if width == 1 {
            // The 16-bit value that is the same part of its range (A.4).
            Curve::table(bytes.iter().map(|entry| u16::from(*entry) * 257))
        } else {
            let (entries, _) = bytes.as_chunks();
            Curve::table(entries.iter().map(|entry| u16::from_be_bytes(*entry)))
        }
    };
    let input = curves(inputs, |index| {
        table(&input_tables[index * input_length..][..input_length])
    })?;
    let output =
        each_curve(|index| table(&output_tables[index * output_length..][..output_length]))?;
    Ok(MultiFunction {
        matrix,
        input,
        grid,
        output,
    })
}

/// The bytes from the offset of each part of a lutAToBType or lutBToAType
/// element (Tables 42 and 44), or `None` for an absent part: the "B" curves, the
/// matrix, the "M" curves, the CLUT and the "A" curves. `reserved` holds bytes
/// 10 and 11.
pub(crate) fn parts(element: &[u8], reserved: [u8; 2]) -> Result<[Option<&[u8]>; 5]> {
    const DATA: u32 = 32;
    if reserved != [0; 2] {
        return Err(malformed(
            "a lookup table's reserved bytes 10 and 11 are not zero",
        ));
    }
    let mut parts = [None; 5];
    for (index, part) in parts.iter_mut().enumerate() {
        let short = || truncated("a lookup table ends before one of its parts");
        let offset = u32_at(element, 12 + 4 * index).ok_or_else(short)?;
        if offset == 0 {
            continue;
        }
        if offset < DATA || offset % 4 != 0 {
            return Err(malformed(
                "a lookup table's offset is inside its header or not a multiple of four",
            ));
        }
        *part = Some(element.get(offset as usize..).ok_or_else(short)?);
    }
    Ok(parts)
}

/// Read a lutAToBType element (Table 42).
fn a_to_b(element: &[u8], inputs: usize, reserved: [u8; 2]) -> Result<Lut<'_>> {
    let [Some(b), matrix, m, clut, a] = parts(element, reserved)? else {
        return Err(malformed("a lutAToBType element has no \"B\" curves"));
    };
    let grid = match (a, clut) {
        (Some(a), Some(clut)) => Some((embedded_curve_list(a, inputs)?, clut_grid(clut, inputs)?)),
        (None, None) if inputs == OUTPUTS => None,
        (None, None) => {
            return Err(malformed(
                "a lutAToBType element without a CLUT has unequal inputs and outputs",
            ));
        }
        _ => {
            return Err(malformed(
                "a lutAToBType element has only one of \"A\" curves and a CLUT",
            ));
        }
    };
    let matrix = match (m, matrix) {
        (Some(m), Some(matrix)) => Some((embedded_curves(m)?, matrix_at(matrix)?)),
        (None, None) => None,
        _ => {
            return Err(malformed(
                "a lutAToBType element has only one of \"M\" curves and a matrix",
            ));
        }
    };
    Ok(Lut {
        lut_type: LutType::LutAToB,
        inputs,
        input_matrix: None,
        grid,
        matrix,
        output: embedded_curves(b)?,
    })
}

/// The CLUT of a lutAToBType or lutBToAType, from its first byte (Tables 43
/// and 45).
pub(crate) fn clut_grid<const N: usize>(clut: &[u8], inputs: usize) -> Result<Grid<'_, N>> {
    const HEADER: usize = 20;
    let [sizes @ .., width, r0, r1, r2] = bytes_at::<HEADER>(clut, 0)?;
    let (used, unused) = sizes.split_at(inputs);
    if unused.iter().any(|size| *size != 0) || [*r0, *r1, *r2] != [0; 3] {
        return Err(malformed("a CLUT's unused or reserved bytes are not zero"));
    }
    if !matches!(width, 1 | 2) {
        return Err(malformed("a CLUT's values are not of one or two bytes"));
    }
    let mut sizes = [0; MOST_INPUTS];
    sizes[..inputs].copy_from_slice(used);
    let (grid, _) = Grid::read(&clut[HEADER..], sizes, inputs, usize::from(*width))?;
    Ok(grid)
}

/// The matrix of a lutAToBType or lutBToAType, from its first byte.
pub(crate) fn matrix_at(bytes: &[u8]) -> Result<Matrix> {
    let mut entries = [0.0; 12];
    for (index, entry) in entries.iter_mut().enumerate() {
        *entry = s15_fixed16_at(bytes, 4 * index)
            .map(fixed_value)
            .ok_or_else(|| truncated("a lookup table ends within its matrix"))?;
    }
    let [a, b, c, d, e, f, g, h, i, offsets @ ..] = entries;
    Ok(Matrix {
        rows: [[a, b, c], [d, e, f], [g, h, i]],
        offsets,
    })
}

/// The curves embedded one after another in a lutAToBType or lutBToAType, each
/// on a four-byte boundary.
struct Sequence<'a>(&'a [u8]);

impl Sequence<'_> {
    fn next(&mut self) -> Result<Curve> {
        let (curve, length) = Curve::read(self.0)?;
        // Without the padding, only an absent next curve can follow.
        self.0 = self.0.get(length.next_multiple_of(4)..).unwrap_or_default();
        Ok(curve)
    }
}

pub(crate) fn embedded_curves<const N: usize>(bytes: &[u8]) -> Result<[Curve; N]> {
    let mut sequence = Sequence(bytes);
    each_curve(|_| sequence.next())
}

/// `count` curves, at most [`MOST_INPUTS`].
pub(crate) fn embedded_curve_list(bytes: &[u8], count: usize) -> Result<Vec<Curve>> {
    let mut sequence = Sequence(bytes);
    curves(count, |_| sequence.next())
}

fn each_curve<const N: usize>(mut read: impl FnMut(usize) -> Result<Curve>) -> Result<[Curve; N]> {
    let mut curves = [const { Curve::IDENTITY }; N];
    for (index, curve) in curves.iter_mut().enumerate() {
        *curve = read(index)?;
    }
    Ok(curves)
}

/// `count` curves, at most [`MOST_INPUTS`].
fn curves(count: usize, mut read: impl FnMut(usize) -> Result<Curve>) -> Result<Vec<Curve>> {
    let mut curves = Vec::new();
    curves
        .try_reserve_exact(count)
        .map_err(|_| Error::OutOfMemory)?;
    for index in 0..count {
        curves.push(read(index)?);
    }
    Ok(curves)
}

pub(crate) fn bytes_at<const N: usize>(bytes: &[u8], at: usize) -> Result<&[u8; N]> {
    bytes
        .get(at..)
        .and_then(<[u8]>::first_chunk)
        .ok_or_else(|| truncated("a lookup table ends within its header"))
}
