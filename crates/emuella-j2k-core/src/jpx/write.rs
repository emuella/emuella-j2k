//! Writing JPX files. The container crate writes the boxes, and here is what
//! they must be for these codestreams.

mod codestream;
mod layers;
mod requirements;
#[cfg(test)]
mod tests;

use super::map_error;
use crate::*;
use alloc::format;
use codestream::Coded;
use container::jpx::write as boxes;

/// Write a JPX file (ISO/IEC 15444-2:2021, Annex M) of what `contents`
/// describes.
///
/// The codestreams are written as they are, from [`encode_general`] or from
/// anywhere else. Their headers and the Reader Requirements box are made from
/// the contents. The file is then as [`read_jpx`] reads it, with no
/// [`JpxFile::departures`].
///
/// ```
/// use emuella_j2k_core::{
///     DecodeOptions, GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions,
///     JpxCodestreamSource, JpxColorSpecification, JpxContents, JpxLimits, compose_jpx,
///     encode_general, decode_jpx_layer, read_jpx, write_jpx,
/// };
///
/// let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
/// // Enumerated colourspace 17 is grey.
/// let grey = JpxColorSpecification::enumerated(17);
/// let contents = JpxContents::new(vec![JpxCodestreamSource::new(codestream)], grey);
/// let file = write_jpx(&contents)?;
///
/// let jpx = read_jpx(&file, &JpxLimits::default())?;
/// assert_eq!((jpx.codestreams.len(), jpx.departures().len()), (1, 0));
/// assert_eq!(decode_jpx_layer(&jpx, 0, &DecodeOptions::default())?.info.width, 2);
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// [`J2kError::InvalidParameter`], naming the field of [`JpxContents`], or
/// [`J2kError::InvalidInput`], for a description that breaks a rule of the
/// text, that contradicts a codestream, or that has what the text reserves, and
/// for something that is not one whole codestream. The first of
/// [`J2kError::Unsupported`], [`J2kError::TruncatedInput`] and
/// [`J2kError::LimitExceeded`] that [`inspect`] gives for a codestream is given
/// here too.
pub fn write_jpx(contents: &JpxContents<'_>) -> Result<Vec<u8>> {
    let sources = boxes::all_codestreams(contents).map_err(map_write_error)?;
    let coded = sources
        .iter()
        .map(|source| Coded::new(&source.bytes))
        .collect::<Result<Vec<_>>>()?;
    let headers = codestream::headers(contents, &coded)?;
    let none = JpxRequirements::new(0, 0, Vec::new(), Vec::new());
    // The file without its codestreams has all that the rest depends on.
    let outline =
        boxes::write_jpx(contents, &headers, &none, None, false).map_err(map_write_error)?;
    let file = read_back(&outline)?;
    let layers = layers::check(&file, &sources, contents)?;
    let requirements = requirements::requirements(&file, &coded, contents, &layers)?;
    let baseline = match contents.baseline {
        true => Some(layers::check_baseline(&file, contents, &headers, &coded)?),
        false => None,
    };
    let output = boxes::write_jpx(contents, &headers, &requirements, baseline, true)
        .map_err(map_write_error)?;
    let file = read_back(&output)?;
    if let Some(departure) = file.departures().first() {
        return Err(broken(format!("{}", departure.rule)));
    }
    let same = file.requirements == requirements
        && file.default_codestream_header == headers.default
        && file.default_layer_header == contents.default_layer_header
        && file.codestream_headers == headers.own
        && file.layer_headers == contents.layer_headers
        && file.composition == contents.composition
        && arranged(&file.metadata) == arranged(&contents.metadata)
        && file.extensions.len() == contents.extensions.len()
        && file
            .extensions
            .iter()
            .zip(&contents.extensions)
            .zip(&headers.extended)
            .all(|((read, given), headers)| {
                read.codestream_headers == *headers
                    && read.layer_headers == given.layer_headers
                    && read.groups == given.groups
                    && (read.repetitions, read.frames, read.start)
                        == (given.repetitions, given.frames, given.start)
            });
    if !same {
        return Err(J2kError::InternalInvariant {
            message: "a JPX file does not have what it was written from".into(),
        });
    }
    for (index, source) in sources.iter().enumerate() {
        if read_jpx_codestream(&file, index)? != source.bytes {
            return Err(J2kError::InternalInvariant {
                message: "a JPX file does not have the codestreams it was written from".into(),
            });
        }
    }
    drop(file);
    Ok(output)
}

/// A metadata box, and how many others it is in.
type Arranged<'c, 'a> = (usize, JpxMetadataPlace, [u8; 4], &'c JpxMetadata<'a>);

/// The boxes of `metadata` place by place, each before what is in it. At a
/// place the labels are first, as they are in the headers of a written file.
fn arranged<'c, 'a>(metadata: &'c [JpxMetadataBox<'a>]) -> Vec<Arranged<'c, 'a>> {
    let mut children = alloc::vec![Vec::new(); metadata.len()];
    let mut rest = Vec::new();
    for (index, one) in metadata.iter().enumerate() {
        match one.parent.and_then(|parent| children.get_mut(parent)) {
            Some(children) => children.push(index),
            None => rest.push(index),
        }
    }
    let order = |index: &usize| {
        (
            metadata[*index].place,
            metadata[*index].box_type != *b"lbl ",
        )
    };
    rest.sort_by_key(order);
    let mut rest: Vec<_> = rest.into_iter().rev().map(|index| (0, index)).collect();
    let mut arranged = Vec::with_capacity(metadata.len());
    while let Some((depth, index)) = rest.pop() {
        let one = &metadata[index];
        arranged.push((depth, one.place, one.box_type, &one.contents));
        let within = children[index].iter().rev();
        rest.extend(within.map(|child| (depth + 1, *child)));
    }
    arranged
}

/// Write the file of [`write_jpx`] in `output`, and give its length.
///
/// # Errors
/// Those of [`write_jpx`], and [`J2kError::BufferTooSmall`] when `output` is
/// shorter than the file. Then nothing is written.
pub fn write_jpx_into(contents: &JpxContents<'_>, output: &mut [u8]) -> Result<usize> {
    let file = write_jpx(contents)?;
    let provided = output.len();
    let place = output
        .get_mut(..file.len())
        .ok_or(J2kError::BufferTooSmall {
            required: file.len(),
            provided,
        })?;
    place.copy_from_slice(&file);
    Ok(file.len())
}

/// Read a file that has been written, whatever its size.
fn read_back(bytes: &[u8]) -> Result<JpxFile<'_>> {
    let limits = JpxLimits::default()
        .with_max_boxes(usize::MAX)
        .with_max_bytes(u64::MAX);
    container::jpx::read_jpx(bytes, &limits).map_err(|error| match map_error(error) {
        J2kError::InvalidInput { message, .. } => broken(message),
        other => other,
    })
}

/// The description breaks the rule that `message` is about.
fn broken(message: String) -> J2kError {
    J2kError::InvalidInput {
        offset: None,
        message: format!("the file described would break a rule: {message}"),
    }
}

fn refuse<T>(parameter: &'static str, message: &'static str) -> Result<T> {
    Err(J2kError::InvalidParameter { parameter, message })
}

fn map_write_error(error: boxes::JpxWriteError) -> J2kError {
    match error {
        boxes::JpxWriteError::Refused { parameter, message } => {
            J2kError::InvalidParameter { parameter, message }
        }
        boxes::JpxWriteError::Allocation(bytes) => J2kError::InvalidInput {
            offset: None,
            message: format!("could not allocate {bytes} bytes for a file"),
        },
        _ => J2kError::InternalInvariant {
            message: "an unknown error of writing a JPX file".into(),
        },
    }
}
