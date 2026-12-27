//! Primary public Rust API for the Emuella JPEG 2000 and HTJ2K codec.
//!
//! This facade keeps the application-facing package and crate names independent
//! from the workspace's internal layering. The pre-release API is implemented by
//! `emuella-j2k-core` and re-exported here.
//!
//! # Choose an operation
//!
//! | Application task | Entry points | Principal contracts |
//! |---|---|---|
//! | Inspect structure without reconstructing samples | [`inspect`] | [`InspectOptions`], [`Metadata`], [`SupportStatus`] |
//! | Learn the layers, decomposition levels and code-blocks of a codestream, and the colour of a file | [`inspect_coding`], [`inspect_file_color`], [`inspect_color_code_points`] | [`CodingInfo`], [`ComponentCodingInfo`], [`FileColorInfo`], [`ColorCodePoints`] |
//! | Decode an owned full image | [`decode`] | [`DecodeOptions`], [`DecodeMode`], [`Image`], [`ImageData`] |
//! | Inspect each rendered channel before decoding | [`decode_rendered_description`], [`decode_rendered_partial_description`] | [`RenderedDescription`], [`ColorModel`], [`ComponentInfo`] |
//! | Discover and fill caller-owned storage | [`decode_shape`], [`decode_component_info`], [`decode_into`] | [`DecodeShape`], [`ComponentInfo`], [`ImageInfo`], [`ImageViewMut`], [`PlaneMut`] |
//! | Select native components, a region or reduction | [`decode_partial`], [`decode_partial_info`], [`decode_partial_component_info`], [`decode_partial_into`] | [`PartialDecodeOptions`], [`ComponentInfo`] |
//! | Render a region, tile, reduction or the first quality layers | [`decode_rendered_partial`], [`decode_rendered_partial_info`], [`decode_rendered_partial_into`] | [`PartialDecodeOptions`], [`IccRenderingIntent`] |
//! | Read repeated windows of a raw codestream | [`SourceDecoder`], [`SourceDecoder::decode_into_with_work`] | [`CodestreamSource`], [`Part1DecodeWork`] |
//! | Prepare a planar read and execute it separately | [`prepare_part1_decode`], [`prepare_part1_decode_from_source`], [`Part1SourceIndex::prepare`], [`execute_prepared_part1_decode`] | [`PreparedPart1Decode`], [`Part1DecodeWorkspace`], [`Part1ExecutionOptions`] |
//! | Decode a JP2 or JPH file from a positioned source, without reading it whole | [`SourceFileDecoder`] | [`SourceFileLimits`], [`CodestreamSource`] |
//! | Find the JPIP data-bins of a raw, JP2 or JPH codestream, and those that a view window needs | [`DataBinIndex`], [`DataBinTiles::plan`], [`DataBinTiles::bins`] | [`DataBinWindow`], [`WindowPlan`], [`TileBins`], [`DataBinBoxes`] |
//! | Make a codestream or a file of the JPIP data-bins that a client holds, all of them or some | [`rebuild_codestream`], [`rebuild_file`] | [`HeldDataBin`], [`DataBinForm`], [`DataBinRebuildLimits`], [`DataBinRebuild`], [`RebuiltImage`] |
//! | Stop a decode that is running | [`decode_with_stop`], [`decode_partial_with_stop`], [`decode_rendered_partial_with_stop`], [`SourceDecoder::decode_with_stop`] | [`J2kError::Cancelled`] |
//! | Render or convert through an ICC profile that Part 1 does not admit | [`DecodeOptions::any_icc_profile`], [`apply_icc_profile`], [`apply_icc_profile_with_black_point_compensation`] | [`IccRenderingIntent`], [`DecodeOptions::icc_black_point_compensation`], [`Image`] |
//! | Encode Part 1 lossless or target-rate output | [`encode`], [`encode_into`] | [`ImageView`], [`EncodeOptions`], [`EncodeQuality`] |
//! | Encode lossless HTJ2K raw/JPH | [`encode_htj2k`], [`encode_htj2k_jph`] | [`Htj2kEncodeOptions`] |
//! | Encode target-rate HTJ2K raw/JPH | [`encode_htj2k_lossy`], [`encode_htj2k_lossy_jph`] | [`Htj2kLossyEncodeOptions`] |
//! | Choose the structure of a raw Part 1 or HTJ2K codestream, or use extensions of Part 2 | [`encode_general`], [`encode_general_with`], [`encode_general_into`], [`general_encode_components`], [`general_encode_requirements`] | [`GeneralEncodeImage`], [`GeneralEncodeOptions`], [`GeneralEncodeMarkers`], [`GeneralEncodePart2`], [`GeneralEncodeControl`] |
//! | Check the decoder's packet-state bound before encoding | [`general_encode_decoder_packet_state`] | [`GeneralEncodePacketState`] |
//! | Write a JP2 or JPH file, with its colour, channels, palette, resolution and metadata, round a codestream or an image | [`wrap_codestream`], [`wrap_codestream_into`], [`encode_general_file`], [`encode_general_file_into`] | [`FileWriteOptions`], [`FileFormat`], [`FileColor`], [`FilePalette`], [`FileChannelDefinition`], [`ResolutionInfo`], [`FileMetadata`], [`FileImageHeader`] |
//! | Read the XML, UUID, UUID Info and Intellectual Property boxes of a JP2 or JPH file | [`read_file_metadata`], [`read_source_file_metadata`] | [`FileMetadataBox`], [`FileMetadata`], [`FileMetadataLimits`] |
//! | Read the bytes of the ICC profiles that a JP2 or JPH file holds | [`read_file_icc_profiles`], [`read_source_file_icc_profiles`] | [`FileIccProfile`], [`FileMetadataLimits`] |
//! | Describe a JPX file, and take any of its codestreams to decode | [`read_jpx`], [`read_jpx_codestream`] | [`JpxFile`], [`JpxLimits`], [`JpxRule`] |
//! | Render one compositing layer of a JPX file | [`decode_jpx_layer`] | [`JpxFile`], [`DecodeOptions`], [`Image`], [`ColorModel`] |
//! | Compose and animate the layers of a JPX file, one picture at a time | [`compose_jpx`] | [`JpxFrames`], [`JpxPausedFrames`], [`JpxFrame`], [`JpxFrameLimits`], [`JpxComposition`] |
//! | Write a JPX file: its codestreams, layers, colour, composition, animation and metadata, with the reader requirements that they need | [`write_jpx`], [`write_jpx_into`] | [`JpxContents`], [`JpxCodestreamSource`], [`JpxLayerHeader`], [`JpxInstruction`] |
//! | Read a Motion JPEG 2000 file: decode its frames and fields, find the one shown at a time, and take its audio samples | [`Mj2Movie::read`], [`Mj2Track::sample_at`], [`Mj2Frame::decode`], [`Mj2Frame::decode_partial`], [`Mj2Frame::decode_rendered_partial`] | [`Mj2Movie`], [`Mj2Track`], [`Mj2Frame`], [`Mj2Picture`], [`Mj2Sample`] |
//! | Write a Motion JPEG 2000 file a frame at a time, of frames that exist or are encoded here, with uncompressed audio and edit lists | [`Mj2Writer::write_frame`], [`Mj2Writer::encode_frame`], [`Mj2Writer::write_audio`], [`Mj2Writer::set_edits`], [`Mj2Writer::finish`] | [`Mj2Writer`], [`Mj2WriteOptions`], [`Mj2VideoOptions`], [`Mj2AudioOptions`], [`Mj2TrackOptions`] |
//!
//! [`DecodeMode::Components`] preserves native sample meaning; rendered output
//! has separate colour, mapping and alpha admission. Inspection success and
//! [`SupportStatus::Supported`] do not approve every later request. Shape
//! discovery can succeed before packet or sample reconstruction fails. Match
//! structured [`J2kError`] variants rather than diagnostic strings.
//!
//! Begin with the [application API map](https://github.com/emuella/emuella-j2k/blob/main/docs/rust-api.md),
//! [caller-output journey](https://github.com/emuella/emuella-j2k/blob/main/docs/caller-owned-output.md)
//! and [structured failures](https://github.com/emuella/emuella-j2k/blob/main/docs/error-handling.md).
//! The [supported-profile guide](https://github.com/emuella/emuella-j2k/blob/main/docs/supported-profiles.md)
//! and [decoder contracts](https://github.com/emuella/emuella-j2k/blob/main/docs/decoding-profiles.md)
//! own exact limits. Selected support is not general JPEG 2000/HTJ2K conformance.
//!
//! # Features and specialised layers
//!
//! Ordinary application examples use default `std` on the host target.
//! `parallel` and `simd` enable `std` and retain serial/scalar fallbacks.
//! Library compilation without default features does not establish availability
//! of every algorithmic route; some resource and source APIs are `std`-gated.
//! See the API map for local generation commands and feature boundaries.
//!
//! Specialised integrations also have resource-bounded lossless encode,
//! reusable decode workspaces, prepared Part 1 requests and positioned-source
//! indexes. They are listed explicitly here and are not prerequisites for a
//! first application. Codestream, container and entropy-coding internals,
//! diagnostics and test fixtures are not part of this facade; the workspace's
//! lower-layer crates can change their APIs in any release.
//!
//! # Evolution
//!
//! Error, classification and option types are `#[non_exhaustive]` so that later
//! releases can add variants and fields. Match with a wildcard arm, and build
//! options from `Default` (or [`Htj2kLossyEncodeOptions::new`]) with the
//! chainable `with_*` setters or field assignment, rather than struct literals.
//!
//! # In-memory start
//!
//! Inspect a small image and check the rendered channels before decoding.
//! For native samples, the same image has a numbered source component.
//!
//! ```
//! use emuella_j2k::{decode, decode_component_info, decode_rendered_description,
//!     encode, inspect, ColorModel, ComponentLayout, DecodeMode, DecodeOptions,
//!     EncodeOptions, ImageInfo, ImageView, InspectOptions, SampleFormat};
//! let samples = [42_u8; 64];
//! let info = ImageInfo::new(8, 8, 1, SampleFormat::U8,
//!     ColorModel::Grayscale, ComponentLayout::Interleaved)?;
//! let bytes = encode(ImageView::Interleaved {
//!     info: &info, samples: &samples, stride_bytes: 8,
//! }, &EncodeOptions::default())?;
//! let metadata = inspect(&bytes, &InspectOptions::default())?;
//! assert_eq!(metadata.image.as_ref().map(|image| (image.width, image.height)), Some((8, 8)));
//!
//! let options = DecodeOptions::default();
//! let output = decode_rendered_description(&bytes, &options)?;
//! assert_eq!(output.image.color_model, ColorModel::Grayscale);
//! assert_eq!(output.channels[0].source_component, None);
//! let image = decode(&bytes, &options)?;
//! assert_eq!(image.component_info, output.channels);
//! let native = options.with_mode(DecodeMode::Components);
//! assert_eq!(decode_component_info(&bytes, &native)?[0].source_component, Some(0));
//! # Ok::<(), emuella_j2k::J2kError>(())
//! ```
//!
//! # Repeated windows over a raw codestream
//!
//! For one window in memory, [`decode_partial`] returns owned components.
//! For repeated reads open a [`SourceDecoder`] once. Here [`SliceSource`]
//! stands in for an immutable positioned file. Both calls select every
//! component of a greyscale image. A [`SourceFileDecoder`] reads JP2 or JPH.
//!
//! ```
//! use emuella_j2k::{decode_partial, encode, ColorModel, ComponentLayout, EncodeOptions,
//!     ImageInfo, ImageView, OutputFormat, PartialDecodeOptions, Region, SampleFormat,
//!     SliceSource, SourceDecoder};
//! let info = ImageInfo::new(8, 8, 1, SampleFormat::U8,
//!     ColorModel::Grayscale, ComponentLayout::Interleaved)?;
//! let samples: [u8; 64] = std::array::from_fn(|i| i as u8);
//! let bytes = encode(ImageView::Interleaved {
//!     info: &info, samples: &samples, stride_bytes: 8,
//! }, &EncodeOptions::default().with_format(OutputFormat::J2kCodestream))?;
//!
//! let decoder = SourceDecoder::open(SliceSource::new(&bytes))?;
//! for x in [0, 4, 0] {
//!     let request = PartialDecodeOptions::default()
//!         .with_region(Some(Region { x, y: 1, width: 4, height: 3 }));
//!     let once = decode_partial(&bytes, &request)?;
//!     let description = decoder.info(&request)?;
//!     let (window, work) = decoder.decode_with_work(&request, None)?;
//!     assert_eq!(window.info, description);
//!     assert_eq!(window, once);
//!     assert!(work.code_blocks_decoded > 0);
//! }
//! decoder.release_retained();
//! # Ok::<(), emuella_j2k::J2kError>(())
//! ```

#![cfg_attr(not(feature = "std"), no_std)]

// Keep this list explicit. A glob would make every public item added to a
// lower-layer crate part of this facade's compatibility surface.

// Results and structured failures.
pub use emuella_j2k_core::{J2kError, Result, UnsupportedFeature};

// Image description, sample storage and caller-owned views.
pub use emuella_j2k_core::{
    ColorModel, ComponentInfo, ComponentLayout, ImageInfo, ImageView, ImageViewMut, Plane,
    PlaneMut, RenderedDescription, SampleEndian, SampleFormat,
};

// Inspection.
pub use emuella_j2k_core::{
    CodestreamInfo, CodestreamKind, CodingInfo, ColorCodePoints, ComponentCodingInfo,
    ContainerInfo, EntropyCoder, FileColorInfo, GridResolution, InputFormat, InspectOptions,
    Metadata, MetadataKind, MetadataRecord, Part2Extension, Part2Info, Part2MarkerSegment,
    ProgressionOrder, ResolutionInfo, SupportStatus, TileGrid, WaveletTransform, inspect,
    inspect_coding, inspect_color_code_points, inspect_file_color,
};

// Full, caller-output and partial decode.
pub use emuella_j2k_core::{
    ComponentDomain, ComponentSelection, DecodeLimits, DecodeMode, DecodeOptions, DecodeShape,
    Image, ImageData, PartialDecodeOptions, Region, ResolutionLevel, TileSelection, decode,
    decode_component_info, decode_into, decode_partial, decode_partial_component_info,
    decode_partial_info, decode_partial_into, decode_partial_with_stop,
    decode_rendered_description, decode_rendered_partial, decode_rendered_partial_description,
    decode_rendered_partial_info, decode_rendered_partial_into, decode_rendered_partial_with_stop,
    decode_shape, decode_with_stop,
};

// ICC profiles.
pub use emuella_j2k_core::{
    IccRenderingIntent, apply_icc_profile, apply_icc_profile_with_black_point_compensation,
};

// Part 1 and HTJ2K encode.
pub use emuella_j2k_core::{
    EncodeOptions, EncodeQuality, Htj2kEncodeOptions, Htj2kLossyEncodeOptions, OutputFormat,
    TileSize, encode, encode_htj2k, encode_htj2k_jph, encode_htj2k_lossy, encode_htj2k_lossy_jph,
    encode_into,
};

// General encode.
pub use emuella_j2k_core::{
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
    GeneralEncodeTileProgression, GeneralEncodeVolume, encode_general, encode_general_into,
    encode_general_with, general_encode_component_depths, general_encode_components,
    general_encode_decoder_packet_state, general_encode_decorrelation, general_encode_requirements,
};

// JP2 and JPH files.
pub use emuella_j2k_core::{
    FileChannelAssociation, FileChannelDefinition, FileChannelKind, FileChannelSource, FileColor,
    FileFormat, FileIccProfile, FileImageHeader, FileMetadata, FileMetadataBox, FileMetadataLimits,
    FileMetadataPlace, FilePalette, FileWriteOptions, SourceFileIccProfiles, SourceFileMetadata,
    encode_general_file, encode_general_file_into, read_file_icc_profiles, read_file_metadata,
    read_source_file_icc_profiles, read_source_file_metadata, wrap_codestream,
    wrap_codestream_into,
};

// JPX files.
pub use emuella_j2k_core::{
    JpxChannelDefinition, JpxChannelFormat, JpxChannelSource, JpxCodestream, JpxCodestreamGroup,
    JpxCodestreamHeader, JpxCodestreamItem, JpxCodestreamSource, JpxColorMethod,
    JpxColorSpecification, JpxCompositingGroup, JpxComposition, JpxContents, JpxCrop, JpxDeparture,
    JpxEntity, JpxFile, JpxFragment, JpxFrame, JpxFrameLimits, JpxFrames, JpxGridResolution,
    JpxImageHeader, JpxInstruction, JpxInstructionSet, JpxLayerExtension, JpxLayerHeader,
    JpxLimits, JpxMetadata, JpxMetadataBox, JpxMetadataPlace, JpxOpacity, JpxPalette,
    JpxPausedFrames, JpxPixelFormat, JpxRegisteredCodestream, JpxRegistration, JpxRequirement,
    JpxRequirements, JpxResolution, JpxRotation, JpxRule, JpxSampleFormat, JpxVendorFeature,
    JpxVendorRequirement, compose_jpx, compose_jpx_thread, decode_jpx_layer, read_jpx,
    read_jpx_codestream, write_jpx, write_jpx_into,
};

// Motion JPEG 2000 files.
pub use emuella_j2k_core::{
    Mj2AudioDescription, Mj2AudioEncoding, Mj2AudioOptions, Mj2CleanAperture, Mj2Codestream,
    Mj2Edit, Mj2EditContent, Mj2FieldCoding, Mj2FieldOrder, Mj2Frame, Mj2FrameDescription,
    Mj2Frames, Mj2GraphicsMode, Mj2Matrix, Mj2Media, Mj2Movie, Mj2OriginalFieldOrder,
    Mj2OriginalFormat, Mj2PcmDescription, Mj2Picture, Mj2PixelAspectRatio, Mj2Presented, Mj2Sample,
    Mj2Samples, Mj2Subsampling, Mj2Track, Mj2TrackOptions, Mj2VideoDescription, Mj2VideoOptions,
    Mj2WriteOptions, Mj2Writer,
};

// Resource-bounded lossless encode.
#[cfg(feature = "std")]
pub use emuella_j2k_core::{
    LosslessEncodeLimits, LosslessEncodeRequirements, encode_lossless_bypass_with_limits,
    encode_with_limits, lossless_bypass_encode_requirements, lossless_encode_requirements,
};

// Reusable decode workspaces.
#[cfg(feature = "std")]
pub use emuella_j2k_core::{Htj2kDecodeWorkspace, decode_htj2k_with_workspace};
pub use emuella_j2k_core::{
    Part1DecodeWorkspace, decode_into_with_workspace, decode_partial_into_with_workspace,
};

// JPIP data-bins.
pub use emuella_j2k_core::{
    DataBin, DataBinAmount, DataBinBoxAmount, DataBinBoxes, DataBinForm, DataBinIndex,
    DataBinRebuild, DataBinRebuildLimits, DataBinStep, DataBinTiles, DataBinWindow, HeldDataBin,
    PrecinctPlace, RebuiltImage, TileBins, WindowPlan, rebuild_codestream, rebuild_file,
};

// Prepared Part 1 requests and positioned sources.
pub use emuella_j2k_core::{
    CodestreamSource, Part1ComponentDecodeRequest, Part1DecodeWork, Part1ExecutionOptions,
    Part1SourceIndex, Part1SourceIndexLimits, Part1SourceInspection, PreparedPart1Decode,
    SliceSource, SourceDecoder, SourceError, SourceErrorKind, SourceFileDecoder, SourceFileLimits,
    SourceMetrics, TileRegionRequest, execute_prepared_part1_decode, inspect_part1_source,
    prepare_part1_decode, prepare_part1_decode_from_source,
};

/// Compile-time boundary checks for the facade's compatibility surface.
///
/// Lower-layer modules, diagnostics and test fixtures are unreachable:
///
/// ```compile_fail,E0432
/// use emuella_j2k::codestream;
/// ```
///
/// ```compile_fail,E0432
/// use emuella_j2k::container;
/// ```
///
/// ```compile_fail,E0432
/// use emuella_j2k::decode_htj2k_cleanup_vlc_output_probe_with_workspace;
/// ```
///
/// Option types cannot be built with struct literals, so fields can be added:
///
/// ```compile_fail,E0639
/// let _ = emuella_j2k::InspectOptions {
///     preserve_raw_metadata: true,
///     classify_support: true,
/// };
/// ```
///
/// ```compile_fail,E0639
/// let _ = emuella_j2k::DecodeOptions {
///     mode: emuella_j2k::DecodeMode::Components,
///     ..emuella_j2k::DecodeOptions::default()
/// };
/// ```
///
/// ```compile_fail,E0639
/// let _ = emuella_j2k::DecodeLimits {
///     max_output_samples: 1,
/// };
/// ```
///
/// Error and classification enums need a wildcard arm, so variants can be added:
///
/// ```compile_fail,E0004
/// fn status(error: &emuella_j2k::J2kError) -> u8 {
///     use emuella_j2k::J2kError::*;
///     match error {
///         InvalidParameter { .. } => 0,
///         InvalidInput { .. } => 1,
///         Source { .. } => 2,
///         TruncatedInput { .. } => 3,
///         Unsupported { .. } => 4,
///         BufferTooSmall { .. } => 5,
///         InternalInvariant { .. } => 6,
///     }
/// }
/// ```
///
/// ```compile_fail,E0004
/// fn class(kind: emuella_j2k::SourceErrorKind) -> u8 {
///     use emuella_j2k::SourceErrorKind::*;
///     match kind {
///         OutOfRange => 0,
///         ShortRead => 1,
///         Io => 2,
///     }
/// }
/// ```
///
/// ```compile_fail,E0004
/// fn known(format: emuella_j2k::InputFormat) -> bool {
///     use emuella_j2k::InputFormat::*;
///     match format {
///         Jp2 | J2kCodestream | Jph | Htj2kCodestream => true,
///         Unknown => false,
///     }
/// }
/// ```
///
/// The supported spellings of the same requests compile:
///
/// ```
/// use emuella_j2k::{DecodeMode, DecodeOptions, InputFormat, J2kError};
/// let options = DecodeOptions::default().with_mode(DecodeMode::Components);
/// assert_eq!(options.mode, DecodeMode::Components);
/// let mut assigned = DecodeOptions::default();
/// assigned.mode = DecodeMode::Components;
/// assert_eq!(assigned, options);
/// fn known(format: InputFormat) -> bool {
///     match format {
///         InputFormat::Unknown => false,
///         _ => true,
///     }
/// }
/// assert!(known(InputFormat::Jp2));
/// let error = J2kError::TruncatedInput { needed: 1, remaining: 0 };
/// assert!(matches!(error, J2kError::TruncatedInput { needed: 1, .. }));
/// let limits = emuella_j2k::DecodeLimits::default().with_max_output_samples(1 << 20);
/// assert_eq!(options.with_limits(limits).limits.max_output_samples, 1 << 20);
/// ```
#[cfg(doctest)]
pub struct FacadeBoundary;

#[cfg(test)]
mod tests {
    extern crate alloc;

    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn facade_exposes_the_primary_api_types() {
        let _ = InspectOptions::default();
        let _ = DecodeOptions::default();
        let _ = EncodeOptions::default();
        let _jph_encoder: fn(ImageView<'_>, &Htj2kEncodeOptions) -> Result<Vec<u8>> =
            encode_htj2k_jph;
        let _lossy: fn(ImageView<'_>, &Htj2kLossyEncodeOptions) -> Result<Vec<u8>> =
            encode_htj2k_lossy;
        let _lossy_jph: fn(ImageView<'_>, &Htj2kLossyEncodeOptions) -> Result<Vec<u8>> =
            encode_htj2k_lossy_jph;
    }

    #[test]
    fn facade_lists_every_re_export_explicitly() {
        // A glob would silently widen the facade whenever a lower layer adds a
        // public item; compile-fail doctests cover the named internal modules.
        let source = include_str!("lib.rs");
        let items = source.split("#[cfg(test)]").next().unwrap();
        let code: Vec<&str> = items
            .lines()
            .map(str::trim_start)
            .filter(|line| !line.starts_with("//"))
            .collect();
        assert!(
            code.iter()
                .any(|line| line.starts_with("pub use emuella_j2k_core::"))
        );
        assert!(
            !code.iter().any(|line| line.contains("::*")),
            "facade re-exports must be explicit"
        );
        assert!(
            !code.iter().any(|line| line.starts_with("pub mod")),
            "facade must not add public modules"
        );
    }
}
