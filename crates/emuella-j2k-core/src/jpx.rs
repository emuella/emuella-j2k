//! The structure and the codestreams of JPX files, which the container crate
//! reads.

use crate::*;
use alloc::borrow::Cow;

mod composition;
mod layer;
mod write;

pub use composition::{
    JpxFrame, JpxFrameLimits, JpxFrames, JpxPausedFrames, compose_jpx, compose_jpx_thread,
};
pub use layer::decode_jpx_layer;
pub use write::{write_jpx, write_jpx_into};

/// Read what a JPX file has: its codestreams, the headers that describe them
/// and the compositing layers, its reader requirements and its metadata.
///
/// No codestream is parsed. [`decode_jpx_layer`] renders a layer, and
/// [`compose_jpx`] the pictures that they make together. A file whose File Type
/// box lists `jpx ` beside `jp2 ` or `jph ` is read here too, and the other
/// entry points still treat it as a JP2 or JPH file.
///
/// ```
/// use emuella_j2k_core::{
///     DecodeMode, DecodeOptions, GeneralEncodeComponent, GeneralEncodeImage,
///     GeneralEncodeOptions, ImageData, JpxLimits, decode, encode_general, read_jpx,
///     read_jpx_codestream,
/// };
///
/// let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
/// # let boxed = |kind: &[u8; 4], contents: &[u8]| {
/// #     [&(contents.len() as u32 + 8).to_be_bytes()[..], kind, contents].concat()
/// # };
/// # let header = [
/// #     boxed(b"ihdr", &[0, 0, 0, 2, 0, 0, 0, 2, 0, 1, 7, 7, 0, 0]),
/// #     boxed(b"colr", &[1, 0, 1, 0, 0, 0, 17]),
/// # ];
/// # let file = [
/// #     boxed(b"jP  ", &[13, 10, 0x87, 10]),
/// #     boxed(b"ftyp", b"jpx \0\0\0\x01jpx "),
/// #     boxed(b"rreq", &[1, 0, 0, 0, 0, 0, 0]),
/// #     boxed(b"jp2h", &header.concat()),
/// #     boxed(b"jp2c", &codestream),
/// # ]
/// # .concat();
/// // `file` is a JPX file that holds the codestream.
/// let jpx = read_jpx(&file, &JpxLimits::default())?;
/// assert_eq!((jpx.codestreams.len(), jpx.layers), (1, 1));
/// assert_eq!(jpx.image_header(0).map(|header| header.width), Some(2));
/// let bytes = read_jpx_codestream(&jpx, 0)?;
/// let options = DecodeOptions::default().with_mode(DecodeMode::Components);
/// assert_eq!(decode(&bytes, &options)?.data, ImageData::Planes(vec![vec![1, 2, 3, 4]]));
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// [`J2kError::Unsupported`] for a raw codestream, for a file whose File Type
/// box does not list `jpx `, and for a Cross-Reference box to another file.
/// [`J2kError::TruncatedInput`] or [`J2kError::InvalidInput`] for a malformed
/// file. [`J2kError::LimitExceeded`], naming the field of [`JpxLimits`], before
/// more is read than that admits.
///
/// A file that only breaks a rule of [`JpxRule`] is read. Look at
/// [`JpxFile::departures`] before the samples: it lists every rule that the file
/// breaks. Samples are given when all of them leave every picture certain, and
/// no function that gives them says again that a rule is broken.
pub fn read_jpx<'a>(input: &'a [u8], limits: &JpxLimits) -> Result<JpxFile<'a>> {
    if input.starts_with(&[0xff, 0x4f]) {
        return Err(unsupported(
            UnsupportedFeature::InputFormat,
            "a raw codestream has no JPX boxes",
        ));
    }
    container::jpx::read_jpx(input, limits).map_err(map_error)
}

/// The bytes of codestream `index` of `file`, whole, to give to [`inspect`],
/// [`decode`] or another entry point that takes a raw codestream. They are
/// borrowed unless the file has them in pieces.
///
/// The samples are those of the codestream: its components, without the
/// palette, channels, colour or registration that the file has for it.
///
/// # Errors
/// [`J2kError::Unsupported`], naming the rule, for a file that breaks one of
/// [`JpxRule`] in a way that leaves a picture in doubt
/// ([`JpxDeparture::doubt`]). [`JpxFile::departures`] lists every rule that the
/// file breaks. The same for a codestream with a fragment in another file, and
/// for one of another compression type than JPEG 2000.
/// [`J2kError::InvalidParameter`] when the file has no codestream `index`.
/// [`J2kError::InvalidInput`] when it is not a codestream of the size and
/// components that its Image Header box states. [`J2kError::LimitExceeded`]
/// when it is in pieces of more bytes together than
/// [`JpxLimits::max_bytes`] of the reading.
pub fn read_jpx_codestream<'a>(file: &JpxFile<'a>, index: usize) -> Result<Cow<'a, [u8]>> {
    if index >= file.codestreams.len() {
        return Err(J2kError::InvalidParameter {
            parameter: "index",
            message: "the file has no codestream of this number",
        });
    }
    container::jpx::read_codestream(file, index).map_err(map_error)
}

fn map_error(error: container::jpx::JpxError) -> J2kError {
    match error {
        container::jpx::JpxError::LimitExceeded {
            limit,
            requested,
            maximum,
        } => J2kError::LimitExceeded {
            limit,
            requested,
            maximum,
        },
        container::jpx::JpxError::Container(error) => map_container_error(error),
        container::jpx::JpxError::Allocation(bytes) => crate::allocation_of(bytes),
        _ => J2kError::InternalInvariant {
            message: "an unknown error of reading a JPX file".into(),
        },
    }
}
