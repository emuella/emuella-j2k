//! The lookup-table transform from the PCS to CMYK that a BToA0Tag holds:
//! lut8Type, lut16Type (ICC.1:2010 10.8 and 10.9) or lutBToAType (10.11).
//!
//! Black-point compensation needs its value for one colour, so nothing else is
//! offered.

use alloc::vec::Vec;

use crate::curve::Curve;
use crate::element::type_signature;
use crate::error::{Result, UnsupportedFeature, malformed, unsupported};
use crate::header::{Header, Pcs};
use crate::lut::{
    Grid, LutType, Matrix, bytes_at, clut_grid, embedded_curve_list, embedded_curves,
    evaluate_each, matrix_at, multi_function, parts,
};

const INPUTS: usize = 3;
const INKS: usize = 4;

pub(crate) struct ToCmyk<'a> {
    /// The encoded value of the PCS colour whose components are all zero.
    black: [f64; INPUTS],
    /// The "B" curves and matrix of a lutBToAType that has a matrix, or the
    /// matrix of the other types, whose arguments are only clipped.
    first: Option<([Curve; INPUTS], Matrix)>,
    /// The "M" curves, the "B" curves where there are no "M" curves, or the
    /// input tables.
    input: Vec<Curve>,
    grid: Grid<'a, INKS>,
    /// The "A" curves or output tables.
    output: [Curve; INKS],
}

impl<'a> ToCmyk<'a> {
    /// Read the whole element of a BToA0Tag of a CMYK profile with `header`.
    pub(crate) fn read(element: &'a [u8], header: &Header) -> Result<Self> {
        let lut_type = match &type_signature(element)? {
            b"mft1" => Some(LutType::Lut8),
            b"mft2" => Some(LutType::Lut16),
            // ICC.1:2001-04 6.4.6 (PDF page 39) has the other two types only.
            b"mBA " if !header.is_version_2() => None,
            _ => {
                return Err(malformed(
                    "a BToA0Tag has an element type that its version does not permit",
                ));
            }
        };
        if header.pcs == Pcs::Xyz && lut_type == Some(LutType::Lut8) {
            return Err(unsupported(
                UnsupportedFeature::LookupTable,
                "a lut8Type has no encoding of PCSXYZ",
            ));
        }
        let [inputs, outputs, last @ ..] = *bytes_at::<4>(element, 8)?;
        if [inputs, outputs].map(usize::from) != [INPUTS, INKS] {
            return Err(malformed(
                "a BToA0Tag of a CMYK profile does not have three inputs and four outputs",
            ));
        }
        let black = match (header.pcs, lut_type) {
            (Pcs::Xyz, _) => [0.0; INPUTS],
            // Table 40: the legacy encoding of zero is 8000h.
            (Pcs::Lab, Some(LutType::Lut16)) => [0.0, 32768.0 / 65535.0, 32768.0 / 65535.0],
            // Table 13: 80h or 8080h.
            (Pcs::Lab, _) => [0.0, 128.0 / 255.0, 128.0 / 255.0],
        };
        let Some(lut_type) = lut_type else {
            return Self::b_to_a(element, last, black);
        };
        let table = multi_function(element, lut_type, INPUTS, last, header.pcs == Pcs::Xyz)?;
        Ok(Self {
            black,
            first: table
                .matrix
                .map(|matrix| ([const { Curve::IDENTITY }; INPUTS], matrix)),
            input: table.input,
            grid: table.grid,
            output: table.output,
        })
    }

    /// Read a lutBToAType element (Table 44).
    fn b_to_a(element: &'a [u8], reserved: [u8; 2], black: [f64; INPUTS]) -> Result<Self> {
        let [Some(b), matrix, m, Some(clut), Some(a)] = parts(element, reserved)? else {
            return Err(malformed(
                "a lutBToAType element of four outputs lacks \"B\" curves, a CLUT or \"A\" curves",
            ));
        };
        let (first, input) = match (matrix, m) {
            (Some(matrix), Some(m)) => (Some((embedded_curves(b)?, matrix_at(matrix)?)), m),
            (None, None) => (None, b),
            _ => {
                return Err(malformed(
                    "a lutBToAType element has only one of \"M\" curves and a matrix",
                ));
            }
        };
        Ok(Self {
            black,
            first,
            input: embedded_curve_list(input, INPUTS)?,
            grid: clut_grid(clut, INPUTS)?,
            output: embedded_curves(a)?,
        })
    }

    /// The inks, 0 to 1, for the PCS colour whose components are all zero:
    /// L\*a\*b\* 0, 0, 0 is XYZ 0, 0, 0.
    pub(crate) fn black(&self) -> [f64; INKS] {
        let mut values = self.black;
        if let Some((curves, matrix)) = &self.first {
            values = matrix.evaluate(evaluate_each(curves, values));
        }
        evaluate_each(&self.output, self.grid.evaluate(&self.input, &values))
    }
}
