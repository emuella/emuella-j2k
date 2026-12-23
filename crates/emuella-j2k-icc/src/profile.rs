//! A validated profile and its tag table (ICC.1:2010 7.3, and ICC.1:2001-04
//! 6.2 for version 2).

use crate::curve::Curve;
use crate::element::{type_signature, u32_at, xyz_element};
use crate::error::{Error, Result, Signature, malformed, truncated};
use crate::header::{Header, LENGTH, RenderingIntent};
use crate::model::{GreyModel, MatrixModel};
use crate::transform::Transform;

/// Bytes of the tag count.
const COUNT: usize = 4;
/// Bytes of one tag table entry.
const ENTRY: usize = 12;

/// An ICC profile of version 2 or 4 whose header and tag table are valid.
///
/// ICC.1:2001-04 states how a version 2 profile is read, and ICC.1:2010 a
/// version 4 one. The package README lists the differences.
///
/// It borrows the profile and allocates nothing. The elements that the tags
/// refer to are checked when a model reads them.
#[derive(Clone, Copy, Debug)]
pub struct Profile<'a> {
    bytes: &'a [u8],
    header: Header,
    /// The tag table's entries, without its count.
    entries: &'a [[u8; ENTRY]],
}

impl<'a> Profile<'a> {
    /// Read the header and tag table of `bytes`, exactly one whole profile.
    ///
    /// # Errors
    ///
    /// Any [`Error`] except [`Error::MissingTag`] and [`Error::OutOfMemory`].
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let header = Header::read(bytes)?;
        let table = || truncated("the profile ends within its tag table");
        let count = u32_at(bytes, LENGTH).ok_or_else(table)?;
        let table_end = usize::try_from(count)
            .ok()
            .and_then(|count| count.checked_mul(ENTRY))
            .and_then(|length| length.checked_add(LENGTH + COUNT))
            .ok_or_else(table)?;
        let (entries, _) = bytes
            .get(LENGTH + COUNT..table_end)
            .ok_or_else(table)?
            .as_chunks::<ENTRY>();
        let profile = Self {
            bytes,
            header,
            entries,
        };
        for entry in entries {
            let (offset, _) = position(entry);
            if offset % 4 != 0 {
                return Err(malformed("a tag does not start on a four-byte boundary"));
            }
            if (offset as usize) < table_end {
                return Err(malformed("a tag overlaps the header or tag table"));
            }
            profile.element(entry)?;
        }
        Ok(profile)
    }

    /// The header.
    #[must_use]
    pub const fn header(&self) -> &Header {
        &self.header
    }

    /// The element of the tag with `signature`, or `None` without one.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] when the tag table repeats the signature, which
    /// leaves its meaning ambiguous.
    pub fn tag(&self, signature: Signature) -> Result<Option<&'a [u8]>> {
        let mut matching = self
            .entries
            .iter()
            .filter(|entry| entry[..4] == signature.0);
        let Some(entry) = matching.next() else {
            return Ok(None);
        };
        if matching.next().is_some() {
            return Err(malformed("the tag table repeats a tag"));
        }
        self.element(entry).map(Some)
    }

    /// The model of the grey tone reproduction curve (ICC.1:2010 F.2), for a
    /// monochrome input, display or output profile.
    ///
    /// It reads `kTRC` even when the profile also holds lookup-table tags,
    /// which ICC.1:2010 8.10.2 ranks first and
    /// [`transform`](Self::transform) uses.
    ///
    /// # Errors
    ///
    /// Any [`Error`] except [`UnsupportedFeature::Version`] and
    /// [`UnsupportedFeature::DeviceClass`].
    ///
    /// [`UnsupportedFeature::Version`]: crate::UnsupportedFeature::Version
    /// [`UnsupportedFeature::DeviceClass`]: crate::UnsupportedFeature::DeviceClass
    pub fn grey_model(&self) -> Result<GreyModel> {
        GreyModel::check(&self.header)?;
        Ok(GreyModel::new(self.curve(b"kTRC")?, self.header.pcs))
    }

    /// The three-component matrix model (ICC.1:2010 F.3), for an input or
    /// display profile with three device channels and PCSXYZ. A version 2
    /// display profile must be of RGB data (ICC.1:2001-04 6.3.2.2, PDF page
    /// 32).
    ///
    /// It reads the curve and matrix column tags even when the profile also
    /// holds lookup-table tags, which ICC.1:2010 8.10.2 ranks first and
    /// [`transform`](Self::transform) uses.
    ///
    /// # Errors
    ///
    /// Any [`Error`] except [`UnsupportedFeature::Version`] and
    /// [`UnsupportedFeature::DeviceClass`].
    ///
    /// [`UnsupportedFeature::Version`]: crate::UnsupportedFeature::Version
    /// [`UnsupportedFeature::DeviceClass`]: crate::UnsupportedFeature::DeviceClass
    pub fn matrix_model(&self) -> Result<MatrixModel> {
        MatrixModel::check(&self.header)?;
        let columns = [
            self.column(b"rXYZ")?,
            self.column(b"gXYZ")?,
            self.column(b"bXYZ")?,
        ];
        let curves = [
            self.curve(b"rTRC")?,
            self.curve(b"gTRC")?,
            self.curve(b"bTRC")?,
        ];
        Ok(MatrixModel::new(curves, columns))
    }

    /// The transform for `intent`, by the precedence of ICC.1:2010 8.10.2:
    /// the lookup-table tag of the intent, then `A2B0`, then the grey or
    /// matrix model. ICC.1:2001-04 0.8 (PDF pages 12 to 13) and Table 20 (PDF
    /// page 28) give a version 2 profile the same order.
    ///
    /// Both colorimetric intents use `A2B1`. The ICC-absolute one also needs
    /// `wtpt`, the media white point. The floating-point tags `D2B0` to `D2B3`
    /// are passed over, as 8.10.2 allows where they are not supported, and
    /// version 2 does not define them. A tag that is chosen and not valid is
    /// an error, not a reason to use another.
    ///
    /// # Errors
    ///
    /// Any [`Error`] except [`UnsupportedFeature::Version`],
    /// [`UnsupportedFeature::DeviceClass`] and [`UnsupportedFeature::Model`].
    ///
    /// [`UnsupportedFeature::Version`]: crate::UnsupportedFeature::Version
    /// [`UnsupportedFeature::DeviceClass`]: crate::UnsupportedFeature::DeviceClass
    /// [`UnsupportedFeature::Model`]: crate::UnsupportedFeature::Model
    pub fn transform(&self, intent: RenderingIntent) -> Result<Transform<'a>> {
        Transform::new(self, intent)
    }

    /// The transform for `intent`, as [`transform`](Self::transform) gives it,
    /// followed by the black-point compensation of ISO 18619:2015.
    ///
    /// The profile's darkest colour, by the method of ISO 18619:2015 4.2.3,
    /// then has a luminance of 0, which is the black of each output of this
    /// package. The PCS white point does not move, and every colour between
    /// moves in proportion in XYZ. A darkest colour lighter than L\* 50 counts as
    /// one of L\* 50, so its luminance stays above 0. The package README
    /// states the method, its limits and the choices that the text leaves open.
    ///
    /// The black point of CMYK data comes from the profile's transform from the
    /// PCS to CMYK for the perceptual intent, `B2A0`, when the profile has any
    /// such transform. That tag must then be present and valid.
    ///
    /// # Errors
    ///
    /// The errors of [`transform`](Self::transform), and any of them for
    /// `B2A0`. The ICC-absolute colorimetric intent, and a data colour space
    /// other than grey, RGB, CMYK and L\*a\*b\*, are
    /// [`UnsupportedFeature::BlackPointCompensation`].
    ///
    /// [`UnsupportedFeature::BlackPointCompensation`]: crate::UnsupportedFeature::BlackPointCompensation
    pub fn transform_with_black_point_compensation(
        &self,
        intent: RenderingIntent,
    ) -> Result<Transform<'a>> {
        Transform::with_black_point_compensation(self, intent)
    }

    fn curve(&self, tag: &[u8; 4]) -> Result<Curve> {
        let element = self.required(tag)?;
        // ICC.1:2001-04 6.4.5, 6.4.19 and 6.4.21 (PDF pages 39 to 42).
        if self.header.is_version_2() && type_signature(element)? != *b"curv" {
            return Err(malformed("a version 2 curve is not of curveType"));
        }
        Curve::parse(element)
    }

    /// A matrix column. `xyz_element` states why version 4 may have negative
    /// values. The rule against them holds for version 2 (ICC.1:2001-04 5.3.10
    /// and 6.5.26, PDF pages 18 and 72).
    fn column(&self, tag: &[u8; 4]) -> Result<[f64; 3]> {
        let column = xyz_element(self.required(tag)?)?;
        if self.header.is_version_2() && column.iter().any(|value| *value < 0.0) {
            return Err(malformed("a version 2 matrix column has a negative value"));
        }
        Ok(column)
    }

    /// Whether the tag table names any of `tags`.
    pub(crate) fn has_any(&self, tags: &[&[u8; 4]]) -> bool {
        self.entries
            .iter()
            .any(|entry| tags.iter().any(|tag| entry[..4] == **tag))
    }

    pub(crate) fn required(&self, tag: &[u8; 4]) -> Result<&'a [u8]> {
        let tag = Signature(*tag);
        self.tag(tag)?.ok_or(Error::MissingTag { tag })
    }

    fn element(&self, entry: &[u8; ENTRY]) -> Result<&'a [u8]> {
        let (offset, size) = position(entry);
        let end = offset as usize;
        end.checked_add(size as usize)
            .and_then(|end| self.bytes.get(offset as usize..end))
            .ok_or_else(|| truncated("a tag extends beyond the profile"))
    }
}

/// A tag table entry's offset and size (7.3.4 and 7.3.5).
fn position(entry: &[u8; ENTRY]) -> (u32, u32) {
    let [_, _, _, _, a, b, c, d, e, f, g, h] = *entry;
    (
        u32::from_be_bytes([a, b, c, d]),
        u32::from_be_bytes([e, f, g, h]),
    )
}
