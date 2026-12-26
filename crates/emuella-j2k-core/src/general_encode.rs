//! The general encoder's public functions: those of
//! `emuella_j2k_codestream::general_encode`, with failures as [`J2kError`] and
//! components taken from an [`ImageView`]. See docs/general-encode.md.

use crate::*;
use alloc::vec::Vec;
use emuella_j2k_codestream::general_encode::{self as encoder, GeneralEncodeError};

pub use emuella_j2k_codestream::general_encode::{
    GeneralEncodeArray, GeneralEncodeBlockCoder, GeneralEncodeBypassStart,
    GeneralEncodeCodeBlockStyle, GeneralEncodeCoding, GeneralEncodeComment, GeneralEncodeComponent,
    GeneralEncodeComponentCollection, GeneralEncodeComponentStage, GeneralEncodeControl,
    GeneralEncodeDcOffsets, GeneralEncodeDeadzone, GeneralEncodeDecomposition,
    GeneralEncodeDecorrelation, GeneralEncodeFrameRate, GeneralEncodeGamma, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeIrreversibleKernel, GeneralEncodeKernel, GeneralEncodeLayers,
    GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePacketHeaders,
    GeneralEncodePacketState, GeneralEncodePart2, GeneralEncodePart2Component,
    GeneralEncodePointTable, GeneralEncodePointTransform, GeneralEncodeProfile,
    GeneralEncodeQuantization, GeneralEncodeRegion, GeneralEncodeRequirements,
    GeneralEncodeReversibleKernel, GeneralEncodeReversibleStep, GeneralEncodeSplit,
    GeneralEncodeStep, GeneralEncodeStepError, GeneralEncodeTileParts,
    GeneralEncodeTileProgression, GeneralEncodeVolume,
};

/// Encode an image as a raw codestream of the structure that `options`
/// describes, or refuse it.
///
/// Unlike [`encode`] and the HTJ2K encoders, which serve bounded profiles, this
/// takes any image area, tile grid, component count, sampling and precision to
/// 27 bits, and most of the coding choices that JPEG 2000 Part 1 and HTJ2K
/// offer. The default options are reversible, so the image decodes to the
/// samples given. The encoder adds no container and never substitutes a choice
/// for one it does not write. [`encode_general_with`] takes quality layers of a
/// target size, and [`encode_general_file`] adds a container.
///
/// It uses as many threads as [`GeneralEncodeControl::default`] allows; their
/// number never changes the codestream. The
/// [general encoding guide](https://github.com/emuella/emuella-j2k/blob/main/docs/general-encode.md)
/// describes what it writes and its use of storage.
///
/// ```
/// use emuella_j2k_core::{
///     ComponentLayout, DecodeMode, DecodeOptions, GeneralEncodeComponent, GeneralEncodeImage,
///     GeneralEncodeOptions, ImageData, decode, encode_general,
/// };
///
/// // A 4 by 2 luminance plane and a chrominance plane of half its width.
/// let luma = [10, 20, 30, 40, 50, 60, 70, 80];
/// let chroma = [1, 2, 3, 4];
/// let components = [
///     GeneralEncodeComponent::new(8, false, &luma, 4),
///     GeneralEncodeComponent::new(8, false, &chroma, 2).with_separation(2, 1),
/// ];
/// let options = GeneralEncodeOptions::default()
///     .with_decomposition_levels(1)
///     .with_tile_size(3, 2);
/// let codestream = encode_general(&GeneralEncodeImage::new(4, 2, &components), &options)?;
///
/// let native = DecodeOptions::default()
///     .with_mode(DecodeMode::Components)
///     .with_target_layout(ComponentLayout::Planar);
/// let image = decode(&codestream, &native)?;
/// assert_eq!(image.data, ImageData::Planes(vec![luma.to_vec(), chroma.to_vec()]));
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// [`J2kError::InvalidParameter`] for a description or option outside its
/// documented range, or coefficients that need more magnitude bit-planes than
/// their guard bits provide; [`J2kError::SampleOutOfRange`] for a sample its
/// component's precision does not hold; [`J2kError::LimitExceeded`] for a count
/// above what the encoder writes. Descriptions and counts are checked before
/// working storage is reserved. No partial codestream is returned.
pub fn encode_general(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
) -> Result<Vec<u8>> {
    encode_general_with(
        image,
        options,
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
    )
}

/// Encode an image as [`encode_general`] does, with progression order changes
/// and optional markers, and within the threads and bytes that `control`
/// allows until its stop flag is set.
///
/// # Errors
/// As [`encode_general`], and [`J2kError::Cancelled`] when stopped. An image
/// that needs more than a limit of `control` is refused as
/// [`J2kError::LimitExceeded`] with that field's name: before any working
/// storage but the matrices of component stages and what decompositions and
/// kernels come to is reserved when [`general_encode_requirements`] already
/// exceed it, and otherwise when its main header or coded data reach it. A
/// quality layer that cannot meet its target is [`J2kError::LayerTargetTooSmall`] or
/// [`J2kError::LayerTargetTooHigh`].
pub fn encode_general_with(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    control: &GeneralEncodeControl<'_>,
) -> Result<Vec<u8>> {
    encoder::encode_with_control(image, options, markers, control).map_err(encode_error)
}

/// Encode an image as [`encode_general_with`] does, appending the codestream
/// to `output`. Its spare capacity is used before it grows, and
/// `max_output_bytes` counts the codestream alone.
///
/// # Errors
/// As [`encode_general_with`]. `output` then keeps exactly what it held.
pub fn encode_general_into(
    image: &GeneralEncodeImage<'_>,
    output: &mut Vec<u8>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    control: &GeneralEncodeControl<'_>,
) -> Result<()> {
    encoder::encode_into(image, options, markers, control, output).map_err(encode_error)
}

/// Tell what [`encode_general_with`] needs for an image, before its samples
/// exist: a component's `samples` may be empty here.
/// See [`general_encode_decoder_packet_state`] for the decoder's tile bound.
///
/// # Errors
/// Those of [`encode_general_with`] that do not depend on samples or limits.
pub fn general_encode_requirements(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<GeneralEncodeRequirements> {
    encoder::requirements(image, options, markers).map_err(encode_error)
}

/// Find the tile that would take the most packet state in this build of the
/// decoder. As for [`general_encode_requirements`], samples may be empty.
/// The count includes every coded component, even for a regional decode.
/// A tile above the bound is reported without preventing an encode. A tile
/// within it can still exceed other limits or require unsupported features.
///
/// ```
/// use emuella_j2k_core::{
///     GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeMarkers,
///     GeneralEncodeOptions, general_encode_decoder_packet_state,
/// };
///
/// let components = [GeneralEncodeComponent::new(8, false, &[], 512)];
/// let image = GeneralEncodeImage::new(512, 256, &components);
/// let state = general_encode_decoder_packet_state(
///     &image, &GeneralEncodeOptions::default(), &GeneralEncodeMarkers::default(),
/// )?;
/// assert!(state.bytes <= state.maximum);
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// As for [`general_encode_requirements`], or if the decoder cannot read or
/// count the planned geometry.
pub fn general_encode_decoder_packet_state(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<GeneralEncodePacketState> {
    encoder::decoder_packet_state(image, options, markers)
        .map_err(encode_error)?
        .map_err(map_codestream_error)
}

/// The depth, in bits, of each component that the codestream has for an image
/// under `part2`, before its samples exist: a component's `samples` may be empty
/// here.
///
/// [`GeneralEncodePart2::component_stages`] give the codestream signed
/// components whose depths hold whatever the image's can make of them, or are
/// one short of its highest value where that is just half the range of the
/// depth. A quantiser step is relative to the depth, so steps of one size need an
/// exponent higher by one for each bit that a component is deeper.
///
/// # Errors
/// Those of [`encode_general_with`] for the stages.
pub fn general_encode_component_depths(
    image: &GeneralEncodeImage<'_>,
    part2: &GeneralEncodePart2<'_>,
) -> Result<Vec<u8>> {
    encoder::component_depths(image, part2).map_err(encode_error)
}

/// Derive the arrays that decorrelate up to 256 components of an image, keeping
/// the `kept` decorrelated ones of most variance, for a
/// [`GeneralEncodeComponentStage`].
///
/// `components` are indices of components that share their sampling, each once.
/// Their samples count as `part2` makes them, after any point transform. All
/// samples are read, which takes a multiplication for each pair of components at
/// each position, on as many threads as `control` allows. Their number has no
/// say in the arrays.
///
/// ```
/// use emuella_j2k_core::{
///     GeneralEncodeComponent, GeneralEncodeComponentStage, GeneralEncodeControl,
///     GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePart2,
///     GeneralEncodeQuantization, GeneralEncodeStep, encode_general_with,
///     general_encode_component_depths, general_encode_decorrelation,
/// };
///
/// // Three components, the second and third nearly the first and its negative.
/// let planes = [
///     [10, 20, 30, 40, 50, 60, 70, 80],
///     [12, 21, 30, 39, 52, 61, 70, 79],
///     [90, 80, 70, 60, 50, 40, 30, 21],
/// ];
/// let components = planes.each_ref().map(|plane| GeneralEncodeComponent::new(8, false, plane, 4));
/// let image = GeneralEncodeImage::new(4, 2, &components);
/// let control = GeneralEncodeControl::default();
/// let part2 = GeneralEncodePart2::default();
/// let arrays = general_encode_decorrelation(&image, &part2, &[0, 1, 2], 3, &control)?;
/// assert!(arrays.variances[0] > 100.0 * arrays.variances[1]);
///
/// let indices = [0, 1, 2];
/// let collections = [arrays.collection(&indices, &indices)];
/// let stages = [GeneralEncodeComponentStage::new(&collections)];
/// let part2 = part2.with_component_stages(&stages);
///
/// // Steps of a 32nd in every component, however deep each is.
/// let depths = general_encode_component_depths(&image, &part2)?;
/// let mut coded = components;
/// for (component, depth) in coded.iter_mut().zip(depths) {
///     let step = GeneralEncodeStep::new(depth + 5, 0)?;
///     *component = component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step));
/// }
/// let codestream = encode_general_with(
///     &GeneralEncodeImage::new(4, 2, &coded),
///     &GeneralEncodeOptions::default().with_decomposition_levels(0),
///     &GeneralEncodeMarkers::default().with_part2(part2),
///     &control,
/// )?;
/// # assert_eq!(codestream[..2], [0xff, 0x4f]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
/// [`J2kError::InvalidParameter`] for `components` or `kept` as above and for
/// planes that an encode refuses, and otherwise as [`encode_general_with`].
pub fn general_encode_decorrelation(
    image: &GeneralEncodeImage<'_>,
    part2: &GeneralEncodePart2<'_>,
    components: &[u16],
    kept: usize,
    control: &GeneralEncodeControl<'_>,
) -> Result<GeneralEncodeDecorrelation> {
    encoder::decorrelation(image, part2, components, kept, control).map_err(encode_error)
}

/// Describe the components of a planar or interleaved image to the general
/// encoder, borrowing the view's samples in either byte order.
///
/// Each has a sample at every point of the image and is coded reversibly;
/// change that with the `with_` methods of [`GeneralEncodeComponent`], or build
/// components directly where planes differ in size. The encoder writes no
/// colour interpretation, so the view's colour model has no effect.
///
/// ```
/// use emuella_j2k_core::{
///     ColorModel, ComponentLayout, GeneralEncodeImage, GeneralEncodeOptions, ImageInfo,
///     ImageView, SampleFormat, encode_general, general_encode_components,
/// };
///
/// let info = ImageInfo::new(2, 2, 3, SampleFormat::U8, ColorModel::Rgb,
///     ComponentLayout::Interleaved)?;
/// let samples = [9; 12];
/// let components = general_encode_components(ImageView::Interleaved {
///     info: &info, samples: &samples, stride_bytes: 6,
/// })?;
/// let options = GeneralEncodeOptions::default().with_component_transform(true);
/// let codestream = encode_general(&GeneralEncodeImage::new(2, 2, &components), &options)?;
/// assert_eq!(codestream[..2], [0xff, 0x4f]);
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// [`J2kError::InvalidParameter`] when the view contradicts its [`ImageInfo`],
/// has a plane of another size than the image or misstates a byte order, and
/// [`J2kError::BufferTooSmall`] when it holds too few bytes.
pub fn general_encode_components(image: ImageView<'_>) -> Result<Vec<GeneralEncodeComponent<'_>>> {
    validate_image_view(&image)?;
    let (ImageView::Planar { info, .. } | ImageView::Interleaved { info, .. }) = image;
    let mut components = Vec::with_capacity(info.components.into());
    match image {
        ImageView::Planar { planes, .. } => {
            for plane in planes {
                validate_plane(
                    "planes",
                    plane.samples.len(),
                    plane.width,
                    plane.height,
                    plane.stride_bytes,
                    plane.sample_format,
                )?;
                if (plane.width, plane.height) != (info.width, info.height) {
                    return Err(J2kError::InvalidParameter {
                        parameter: "planes",
                        message: "every plane must be the size of the image",
                    });
                }
                components.push(component(
                    plane.samples,
                    plane.stride_bytes,
                    plane.sample_format,
                ));
            }
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => {
            let sample_bytes = info.sample_format.bytes_per_sample();
            for index in 0..usize::from(info.components) {
                components.push(
                    component(
                        &samples[index * sample_bytes..],
                        stride_bytes,
                        info.sample_format,
                    )
                    .with_step_bytes(usize::from(info.components) * sample_bytes),
                );
            }
        }
    }
    Ok(components)
}

fn component(
    samples: &[u8],
    stride_bytes: usize,
    format: SampleFormat,
) -> GeneralEncodeComponent<'_> {
    GeneralEncodeComponent::new(format.bits_per_sample, format.signed, samples, stride_bytes)
        .with_big_endian(format.byte_order == Some(SampleEndian::Big))
}

fn encode_error(error: GeneralEncodeError) -> J2kError {
    match error {
        GeneralEncodeError::InvalidParameter {
            parameter, message, ..
        } => J2kError::InvalidParameter { parameter, message },
        GeneralEncodeError::SampleOutOfRange { component, x, y } => {
            J2kError::SampleOutOfRange { component, x, y }
        }
        GeneralEncodeError::MagnitudeOverflow { .. } => J2kError::InvalidParameter {
            parameter: "guard_bits",
            message: "a component's coefficients need more magnitude bit-planes than its sub-bands declare",
        },
        GeneralEncodeError::LimitExceeded {
            resource,
            requested,
            limit,
        } => J2kError::LimitExceeded {
            // The budgets go by the names of their fields.
            limit: match resource {
                "working bytes" => "max_working_bytes",
                "output bytes" => "max_output_bytes",
                resource => resource,
            },
            requested,
            maximum: limit,
        },
        GeneralEncodeError::LayerTargetTooSmall {
            layer,
            needed,
            target,
        } => J2kError::LayerTargetTooSmall {
            layer,
            needed,
            target,
        },
        GeneralEncodeError::LayerTargetTooHigh {
            layer,
            reached,
            target,
        } => J2kError::LayerTargetTooHigh {
            layer,
            reached,
            target,
        },
        GeneralEncodeError::Cancelled => J2kError::Cancelled,
        GeneralEncodeError::AllocationFailed { bytes } => allocation_of(bytes),
        GeneralEncodeError::Internal { message } => J2kError::InternalInvariant {
            message: message.into(),
        },
        // `SizeOverflow`, the one kind left.
        error => J2kError::InvalidInput {
            offset: None,
            message: alloc::string::ToString::to_string(&error),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use emuella_j2k_codestream::ProgressionOrder;

    #[test]
    fn every_failure_maps_to_its_kind() {
        let limit = |resource| GeneralEncodeError::LimitExceeded {
            resource,
            requested: 7,
            limit: 5,
        };
        let exceeded = |limit| J2kError::LimitExceeded {
            limit,
            requested: 7,
            maximum: 5,
        };
        let failed = |message: &str| J2kError::InvalidInput {
            offset: None,
            message: message.into(),
        };
        for (error, expected) in [
            (
                GeneralEncodeError::InvalidParameter {
                    parameter: "tile_size",
                    component: None,
                    message: "why",
                },
                J2kError::InvalidParameter {
                    parameter: "tile_size",
                    message: "why",
                },
            ),
            (
                GeneralEncodeError::SampleOutOfRange {
                    component: 1,
                    x: 2,
                    y: 3,
                },
                J2kError::SampleOutOfRange {
                    component: 1,
                    x: 2,
                    y: 3,
                },
            ),
            (limit("working bytes"), exceeded("max_working_bytes")),
            (limit("output bytes"), exceeded("max_output_bytes")),
            (limit("tiles"), exceeded("tiles")),
            (
                GeneralEncodeError::LayerTargetTooSmall {
                    layer: 3,
                    needed: 7,
                    target: 5,
                },
                J2kError::LayerTargetTooSmall {
                    layer: 3,
                    needed: 7,
                    target: 5,
                },
            ),
            (
                GeneralEncodeError::LayerTargetTooHigh {
                    layer: 3,
                    reached: 5,
                    target: 7,
                },
                J2kError::LayerTargetTooHigh {
                    layer: 3,
                    reached: 5,
                    target: 7,
                },
            ),
            (GeneralEncodeError::Cancelled, J2kError::Cancelled),
            (
                GeneralEncodeError::AllocationFailed { bytes: 9 },
                J2kError::AllocationFailed { bytes: Some(9) },
            ),
            (
                GeneralEncodeError::SizeOverflow,
                failed("encoding size overflowed"),
            ),
            (
                GeneralEncodeError::Internal { message: "why" },
                J2kError::InternalInvariant {
                    message: "why".into(),
                },
            ),
        ] {
            assert_eq!(encode_error(error), expected);
        }
        assert!(matches!(
            encode_error(GeneralEncodeError::MagnitudeOverflow { component: 0 }),
            J2kError::InvalidParameter {
                parameter: "guard_bits",
                ..
            }
        ));
    }

    #[test]
    fn one_progression_type_serves_both_crates() {
        let options: GeneralEncodeOptions =
            GeneralEncodeOptions::default().with_progression(crate::ProgressionOrder::Rpcl);
        assert_eq!(options.progression, ProgressionOrder::Rpcl);
    }
}
