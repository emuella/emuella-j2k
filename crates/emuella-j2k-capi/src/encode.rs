//! Encoding, raw and in JP2 and JPH files.
//!
//! The adapter reads the caller's descriptions, calls the facade's general
//! encoder or file writer, and lends or copies the bytes back. The contract is
//! `docs/c-abi-safety-contract.md`, under "Encoding".

use super::*;
use emuella_j2k::{
    ColorCodePoints, FileChannelAssociation, FileChannelDefinition, FileChannelKind,
    FileChannelSource, FileColor, FileFormat, FileImageHeader, FileMetadata, FilePalette,
    FileWriteOptions, GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeComment, GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeFrameRate,
    GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers,
    GeneralEncodeOptions, GeneralEncodePacketHeaders, GeneralEncodeProfile,
    GeneralEncodeQuantization, GeneralEncodeRegion, GeneralEncodeStep, GeneralEncodeStepError,
    GeneralEncodeTileParts, GeneralEncodeTileProgression, GeneralEncodeVolume, ProgressionOrder,
    ResolutionInfo, encode_general_file, encode_general_with, general_encode_requirements,
    wrap_codestream,
};
use std::mem::offset_of;
use std::slice;

/// A writer callback returned a non-zero status.
pub const EMUELLA_J2K_STATUS_WRITER_IO: EmuellaJ2kStatus = 8;

/// Most components of an image to encode, and of an image header.
pub const EMUELLA_J2K_ENCODE_MAX_COMPONENTS: u32 = 16_384;
/// Most progression order volumes of one encode, in the image and all its
/// tiles together; a C request limit, not codec admission.
pub const EMUELLA_J2K_ENCODE_MAX_VOLUMES: u32 = 1 << 20;
/// Most bytes that a writer callback receives at once by default: 1 MiB.
pub const EMUELLA_J2K_ENCODED_DEFAULT_PIECE_BYTES: usize = 1 << 20;

/// No profile: any structure that the options describe.
pub const EMUELLA_J2K_PROFILE_UNRESTRICTED: u8 = 0;
/// The 2K digital cinema profile: up to 2048 by 1080 samples, and up to 60
/// frames a second.
pub const EMUELLA_J2K_PROFILE_CINEMA_2K: u8 = 1;
/// The 4K digital cinema profile: up to 4096 by 2160 samples, and up to 30
/// frames a second.
pub const EMUELLA_J2K_PROFILE_CINEMA_4K: u8 = 2;

/// A component without a region of interest.
pub const EMUELLA_J2K_REGION_NONE: u8 = 0;
/// The region of interest is a rectangle of the component's samples.
pub const EMUELLA_J2K_REGION_RECTANGLE: u8 = 1;
/// The region of interest is the samples whose byte in a mask is not zero.
pub const EMUELLA_J2K_REGION_MASK: u8 = 2;

/// No quantisation, with the reversible 5-3 wavelet transform. No steps.
pub const EMUELLA_J2K_QUANTIZATION_REVERSIBLE: u8 = 0;
/// One step for the lowest sub-band, from which the others follow, with the
/// irreversible 9-7 wavelet transform.
pub const EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED: u8 = 1;
/// One step for each sub-band, with the irreversible 9-7 wavelet transform.
pub const EMUELLA_J2K_QUANTIZATION_SCALAR_EXPOUNDED: u8 = 2;

/// Every code-block coded as in Part 1.
pub const EMUELLA_J2K_BLOCK_CODER_CLASSIC: u8 = 0;
/// Every code-block coded as in Part 15 (HTJ2K).
pub const EMUELLA_J2K_BLOCK_CODER_HIGH_THROUGHPUT: u8 = 1;
/// Each code-block coded in the way of the two that takes fewer bytes.
pub const EMUELLA_J2K_BLOCK_CODER_MIXED: u8 = 2;

/// High-throughput code-blocks have a cleanup pass alone.
pub const EMUELLA_J2K_HT_PASSES_CLEANUP: u8 = 0;
/// High-throughput code-blocks have refinement passes as well.
pub const EMUELLA_J2K_HT_PASSES_REFINEMENT: u8 = 1;

/// Code-block style bit: selective arithmetic coding bypass.
pub const EMUELLA_J2K_CODE_BLOCK_BYPASS: u8 = 1;
/// Code-block style bit: reset of contexts after each coding pass.
pub const EMUELLA_J2K_CODE_BLOCK_RESET_CONTEXTS: u8 = 2;
/// Code-block style bit: termination of each coding pass.
pub const EMUELLA_J2K_CODE_BLOCK_TERMINATE_EACH_PASS: u8 = 4;
/// Code-block style bit: vertically causal contexts.
pub const EMUELLA_J2K_CODE_BLOCK_VERTICALLY_CAUSAL: u8 = 8;
/// Code-block style bit: predictable termination.
pub const EMUELLA_J2K_CODE_BLOCK_PREDICTABLE_TERMINATION: u8 = 16;
/// Code-block style bit: segmentation symbols.
pub const EMUELLA_J2K_CODE_BLOCK_SEGMENTATION_SYMBOLS: u8 = 32;

/// Packets by layer, resolution level, component and position.
pub const EMUELLA_J2K_PROGRESSION_LRCP: u8 = 0;
/// Packets by resolution level, layer, component and position.
pub const EMUELLA_J2K_PROGRESSION_RLCP: u8 = 1;
/// Packets by resolution level, position, component and layer.
pub const EMUELLA_J2K_PROGRESSION_RPCL: u8 = 2;
/// Packets by position, component, resolution level and layer.
pub const EMUELLA_J2K_PROGRESSION_PCRL: u8 = 3;
/// Packets by component, position, resolution level and layer.
pub const EMUELLA_J2K_PROGRESSION_CPRL: u8 = 4;

/// One tile-part for each tile.
pub const EMUELLA_J2K_TILE_PARTS_SINGLE: u8 = 0;
/// A tile-part for each resolution level of a tile.
pub const EMUELLA_J2K_TILE_PARTS_BY_RESOLUTION: u8 = 1;
/// A tile-part for each component of a tile.
pub const EMUELLA_J2K_TILE_PARTS_BY_COMPONENT: u8 = 2;

/// Packet headers in the bit stream, each before its packet's data.
pub const EMUELLA_J2K_PACKET_HEADERS_BIT_STREAM: u8 = 0;
/// Packet headers packed in the main header.
pub const EMUELLA_J2K_PACKET_HEADERS_MAIN_HEADER: u8 = 1;
/// Packet headers packed in the tile-part headers.
pub const EMUELLA_J2K_PACKET_HEADERS_TILE_PART_HEADERS: u8 = 2;

/// One quality layer of everything. No layer values.
pub const EMUELLA_J2K_LAYERS_ONE: u8 = 0;
/// Each layer value is the coding passes that the layer adds.
pub const EMUELLA_J2K_LAYERS_PASSES: u8 = 1;
/// Each layer value is the bytes of the codestream up to the layer.
pub const EMUELLA_J2K_LAYERS_BYTES: u8 = 2;
/// Each layer value is the size of the codestream up to the layer, in
/// thousandths of a bit for each sample of all components.
pub const EMUELLA_J2K_LAYERS_MILLIBITS_PER_SAMPLE: u8 = 3;
/// Each layer value is the peak signal-to-noise ratio up to the layer, in
/// thousandths of a decibel, as the encoder estimates it.
pub const EMUELLA_J2K_LAYERS_PSNR_MILLIDECIBELS: u8 = 4;

/// A comment of any bytes.
pub const EMUELLA_J2K_COMMENT_BINARY: u8 = 0;
/// A comment of ISO/IEC 8859-15 text.
pub const EMUELLA_J2K_COMMENT_LATIN: u8 = 1;

/// Greyscale.
pub const EMUELLA_J2K_FILE_COLOR_GRAYSCALE: u8 = 0;
/// sRGB.
pub const EMUELLA_J2K_FILE_COLOR_SRGB: u8 = 1;
/// sYCC.
pub const EMUELLA_J2K_FILE_COLOR_SYCC: u8 = 2;
/// The restricted ICC profile given, which a JP2 or JPH file may hold.
pub const EMUELLA_J2K_FILE_COLOR_RESTRICTED_ICC: u8 = 3;
/// The input ICC profile given, of any kind, which only a JPH file may hold.
pub const EMUELLA_J2K_FILE_COLOR_ANY_ICC: u8 = 4;
/// No colour specification, which only a JPH file may lack.
pub const EMUELLA_J2K_FILE_COLOR_UNSPECIFIED: u8 = 5;
/// The code points of Rec. ITU-T H.273 | ISO/IEC 23091-2 given, which only a
/// JPH file may hold.
pub const EMUELLA_J2K_FILE_COLOR_PARAMETERIZED: u8 = 6;

/// A channel is a component as it is.
pub const EMUELLA_J2K_CHANNEL_SOURCE_COMPONENT: u8 = 0;
/// A channel is a component's samples looked up in a palette column.
pub const EMUELLA_J2K_CHANNEL_SOURCE_PALETTE: u8 = 1;

/// Channel kind: a colour.
pub const EMUELLA_J2K_CHANNEL_KIND_COLOR: u16 = 0;
/// Channel kind: straight opacity.
pub const EMUELLA_J2K_CHANNEL_KIND_OPACITY: u16 = 1;
/// Channel kind: opacity that the colour samples are already multiplied by.
pub const EMUELLA_J2K_CHANNEL_KIND_PREMULTIPLIED_OPACITY: u16 = 2;
/// Channel kind: a colour whose meaning is the application's, in a JPH file.
pub const EMUELLA_J2K_CHANNEL_KIND_APPLICATION_DEFINED: u16 = 3;
/// Channel kind: a meaning that the file does not give.
pub const EMUELLA_J2K_CHANNEL_KIND_UNSPECIFIED: u16 = 65_535;

/// Channel association: the whole image. Others are the number of a colour,
/// from 1, or `EMUELLA_J2K_CHANNEL_ASSOCIATION_NONE`.
pub const EMUELLA_J2K_CHANNEL_ASSOCIATION_IMAGE: u16 = 0;
/// Channel association: no colour.
pub const EMUELLA_J2K_CHANNEL_ASSOCIATION_NONE: u16 = 65_535;

/// An XML box. `data` is the document.
pub const EMUELLA_J2K_METADATA_XML: u8 = 0;
/// A UUID box. `ids` is its one identifier and `data` what follows it.
pub const EMUELLA_J2K_METADATA_UUID: u8 = 1;
/// A UUID Info box. `ids` are its identifiers and `data` its URL in UTF-8,
/// without a terminating NUL.
pub const EMUELLA_J2K_METADATA_UUID_INFO: u8 = 2;
/// An Intellectual Property box. `data` is its contents.
pub const EMUELLA_J2K_METADATA_INTELLECTUAL_PROPERTY: u8 = 3;

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A quantiser step: an exponent of 0 to 31 and a mantissa of 0 to 2047.
/// `emuella_j2k_encode_step_derived_for_size` gives the one for a size.
pub struct EmuellaJ2kEncodeStepV0 {
    pub exponent: u8,
    pub reserved_byte: u8,
    pub mantissa: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A precinct's size as powers of two.
pub struct EmuellaJ2kPrecinctV0 {
    pub width_exponent: u8,
    pub height_exponent: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// How to transform and code a component. A null pointer to this structure
/// selects 5 decomposition levels, code-blocks of 64 by 64 (both exponents 6),
/// no style bits, the classic coder and maximal precincts.
pub struct EmuellaJ2kEncodeCodingV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub decomposition_levels: u8,
    /// The width of a code-block as a power of two.
    pub code_block_width_exponent: u8,
    /// The height of a code-block as a power of two.
    pub code_block_height_exponent: u8,
    /// A sum of `EMUELLA_J2K_CODE_BLOCK_*` bits.
    pub code_block_style: u8,
    /// An `EMUELLA_J2K_BLOCK_CODER_*` value.
    pub block_coder: u8,
    /// An `EMUELLA_J2K_HT_PASSES_*` value; zero for the classic coder.
    pub ht_passes: u8,
    /// Precincts given, up to 33.
    pub precinct_count: u16,
    /// Precincts by resolution level, the lowest first. Levels beyond the
    /// count have maximal ones, whose exponents are 15. Those given beyond the
    /// levels that the component has are not used, so one array may serve
    /// components of any.
    pub precincts: *const EmuellaJ2kPrecinctV0,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// One component of an image to encode. The components of an image are an
/// array of these, all with the same `struct_size`, which is also the distance
/// from one to the next. A size that ends before `region_mask`, as this
/// structure first did, is accepted, and has no region of interest.
pub struct EmuellaJ2kEncodeComponentV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The component's own rows, in samples of `bits_per_sample` rounded up to
    /// whole bytes, sign-extended when signed. A sample outside the declared
    /// precision is refused, not clamped.
    pub samples: *const u8,
    /// Initialised bytes at `samples`, any between rows and samples included.
    pub sample_bytes: usize,
    /// Bytes from the start of one row to the next.
    pub stride_bytes: usize,
    /// Bytes from the start of one sample to the next in its row, or zero where
    /// they follow one another. A larger step reads one component of
    /// interleaved samples.
    pub step_bytes: usize,
    /// How to code this component, or null for the way of the options.
    pub coding: *const EmuellaJ2kEncodeCodingV0,
    /// The quantiser steps: none, one or one for each sub-band, the lowest
    /// first, by `quantization`.
    pub steps: *const EmuellaJ2kEncodeStepV0,
    pub step_count: u32,
    /// Precision, 1 to 27 bits.
    pub bits_per_sample: u8,
    /// One where samples are two's complement, or zero.
    pub is_signed: u8,
    /// One where the most significant byte of a sample comes first, or zero.
    pub big_endian: u8,
    /// Horizontal distance between samples on the reference grid. Zero is as 1.
    pub horizontal_separation: u8,
    /// Vertical distance between samples on the reference grid. Zero is as 1.
    pub vertical_separation: u8,
    /// An `EMUELLA_J2K_QUANTIZATION_*` value.
    pub quantization: u8,
    /// One where `guard_bits` is set, or zero for the encoder's choice.
    pub has_guard_bits: u8,
    /// Guard bits, 0 to 7; zero without `has_guard_bits`.
    pub guard_bits: u8,
    pub reserved_word: u32,
    /// One byte for each sample of the component, in rows of its own, zero for
    /// a sample outside the region; null for a region that is not a mask.
    pub region_mask: *const u8,
    /// Initialised bytes at `region_mask`, any between rows included.
    pub region_mask_bytes: usize,
    /// Bytes from the start of one row of the mask to the next.
    pub region_mask_stride_bytes: usize,
    /// Columns of the component left of a region that is a rectangle.
    pub region_x: u32,
    /// Rows of the component above it.
    pub region_y: u32,
    /// Its columns.
    pub region_width: u32,
    /// Its rows.
    pub region_height: u32,
    /// An `EMUELLA_J2K_REGION_*` value. Fields that it does not use must be
    /// zero. The samples of the region are coded before the others.
    pub region: u8,
    pub region_reserved_bytes: [u8; 7],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// An image to encode: an area of the reference grid and its components.
pub struct EmuellaJ2kEncodeImageV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub width: u32,
    pub height: u32,
    /// Horizontal offset of the image on the reference grid.
    pub x_origin: u32,
    /// Vertical offset of the image on the reference grid.
    pub y_origin: u32,
    pub components: *const EmuellaJ2kEncodeComponentV0,
    /// Components, 1 to `EMUELLA_J2K_ENCODE_MAX_COMPONENTS`.
    pub component_count: u32,
    pub reserved_word: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// How to encode an image. A null pointer to this structure is as one with
/// every field after `reserved` zero. A size that ends before
/// `frame_rate_frames`, as this structure first did, is accepted, and has no
/// profile.
pub struct EmuellaJ2kEncodeOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// How to code components without a way of their own, or null for the
    /// default that `EmuellaJ2kEncodeCodingV0` describes.
    pub coding: *const EmuellaJ2kEncodeCodingV0,
    /// Tile width, or zero, with a zero height, for one tile.
    pub tile_width: u32,
    pub tile_height: u32,
    /// Horizontal offset of the first tile on the reference grid.
    pub tile_x_origin: u32,
    /// Vertical offset of the first tile on the reference grid.
    pub tile_y_origin: u32,
    /// An `EMUELLA_J2K_PROGRESSION_*` value.
    pub progression: u8,
    /// One to decorrelate the first three components, or zero.
    pub component_transform: u8,
    /// An `EMUELLA_J2K_TILE_PARTS_*` value.
    pub tile_parts: u8,
    pub reserved_bytes: [u8; 5],
    /// How many frames there are in `frame_rate_seconds`, for a cinema profile;
    /// zero without one.
    pub frame_rate_frames: u32,
    /// How many seconds `frame_rate_frames` last, for a cinema profile; zero
    /// without one. A rate such as 24000 frames in 1001 seconds is exact.
    pub frame_rate_seconds: u32,
    /// An `EMUELLA_J2K_PROFILE_*` value. The codestream declares the profile
    /// and keeps it: the encoder refuses a description outside it.
    pub profile: u8,
    pub profile_reserved_bytes: [u8; 7],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A progression order volume. Ends are exclusive and may lie past the image's
/// own: 33 resolution levels, 16384 components and 65535 layers are all.
pub struct EmuellaJ2kEncodeVolumeV0 {
    /// An `EMUELLA_J2K_PROGRESSION_*` value.
    pub progression: u8,
    pub first_resolution: u8,
    pub end_resolution: u8,
    pub reserved_byte: u8,
    pub first_component: u16,
    pub end_component: u16,
    pub end_layer: u16,
    pub reserved_short: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// The progression order volumes of one tile, in place of the image's.
pub struct EmuellaJ2kEncodeTileProgressionV0 {
    pub volumes: *const EmuellaJ2kEncodeVolumeV0,
    pub volume_count: u32,
    /// Tile index, in raster order from zero.
    pub tile: u16,
    pub reserved_short: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A comment for the main header, of 1 to 65531 bytes.
pub struct EmuellaJ2kEncodeCommentV0 {
    pub data: *const u8,
    pub data_bytes: usize,
    /// An `EMUELLA_J2K_COMMENT_*` value.
    pub kind: u8,
    pub reserved_bytes: [u8; 7],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// Optional markers and quality layers. A null pointer to this structure is as
/// one with every field after `reserved` zero.
pub struct EmuellaJ2kEncodeMarkersV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Progression order volumes for every tile, in codestream order.
    pub progression_volumes: *const EmuellaJ2kEncodeVolumeV0,
    /// Tiles with volumes of their own, in ascending tile order.
    pub tile_progressions: *const EmuellaJ2kEncodeTileProgressionV0,
    /// Comments, in order.
    pub comments: *const EmuellaJ2kEncodeCommentV0,
    /// One value for each quality layer, as `layers` says.
    pub layer_values: *const u64,
    pub progression_volume_count: u32,
    pub tile_progression_count: u32,
    pub comment_count: u32,
    pub layer_count: u32,
    /// An `EMUELLA_J2K_LAYERS_*` value.
    pub layers: u8,
    /// One to start each packet with an SOP marker segment, or zero.
    pub start_of_packet: u8,
    /// One to end each packet header with an EPH marker, or zero.
    pub end_of_packet_header: u8,
    /// One to list the length of every tile-part in TLM marker segments, or
    /// zero.
    pub tile_part_lengths: u8,
    /// One to list the length of every packet in PLT marker segments, or zero.
    pub packet_lengths: u8,
    /// An `EMUELLA_J2K_PACKET_HEADERS_*` value.
    pub packet_headers: u8,
    pub reserved_bytes: [u8; 2],
    /// The extensions of Part 2, or null for none. A structure that ends before
    /// this field, as the first version did, is accepted and has none.
    pub part2: *const EmuellaJ2kEncodePart2V0,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Limits of one encode. A null pointer to this structure is as one with every
/// field after `reserved` zero.
///
/// Set both `max_working_bytes` and `max_output_bytes` for an image or
/// parameters that come from someone who is not trusted. Neither bounds the
/// other: a small image of many tiles or components needs working storage that
/// its codestream does not show.
pub struct EmuellaJ2kEncodeControlV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Most bytes of working storage at once, besides the image and the
    /// output, or zero for no ceiling.
    pub max_working_bytes: u64,
    /// Most bytes of codestream, or zero for no ceiling. The boxes of a file
    /// are not counted. Comments that alone take more are refused before any
    /// of them is copied into the codestream.
    pub max_output_bytes: u64,
    /// Most threads, counting the calling one, or zero for the build's
    /// default. More than 64 act as 64.
    pub max_threads: u32,
    pub reserved_word: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What an image needs to be encoded, as far as its samples have no say.
pub struct EmuellaJ2kEncodeRequirementsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Samples in all components together.
    pub component_samples: u64,
    /// Code-blocks in all tile-components together.
    pub code_blocks: u64,
    /// Working bytes on one thread, besides the coded data, whose size depends
    /// on the samples. An encode needs a larger `max_working_bytes`.
    pub working_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// The precision and sign of a component or palette column.
pub struct EmuellaJ2kSampleFormatV0 {
    pub bits_per_sample: u8,
    /// One where samples are two's complement, or zero.
    pub is_signed: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// An image header that the codestream must agree with.
pub struct EmuellaJ2kFileImageHeaderV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub width: u32,
    pub height: u32,
    pub components: *const EmuellaJ2kSampleFormatV0,
    pub component_count: u32,
    pub reserved_word: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Where a channel comes from.
pub struct EmuellaJ2kFileChannelSourceV0 {
    pub component: u16,
    /// The palette column; zero for a component as it is.
    pub column: u16,
    /// An `EMUELLA_J2K_CHANNEL_SOURCE_*` value.
    pub kind: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A palette and the channels that a file makes with it.
pub struct EmuellaJ2kFilePaletteV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The format of each column, 1 to 255 of them.
    pub columns: *const EmuellaJ2kSampleFormatV0,
    /// The values, one entry of every column after another.
    pub values: *const i64,
    /// Where each channel comes from, in channel order.
    pub channels: *const EmuellaJ2kFileChannelSourceV0,
    /// The columns times the entries, of which there are at most 1024.
    pub value_count: u32,
    pub column_count: u32,
    pub channel_count: u32,
    pub reserved_word: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What a channel means.
pub struct EmuellaJ2kFileChannelDefinitionV0 {
    /// Channel index, from zero.
    pub channel: u16,
    /// An `EMUELLA_J2K_CHANNEL_KIND_*` value.
    pub kind: u16,
    /// The number of a colour, from 1, or an
    /// `EMUELLA_J2K_CHANNEL_ASSOCIATION_*` value.
    pub association: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A metadata box for a file.
pub struct EmuellaJ2kFileMetadataV0 {
    pub data: *const u8,
    pub data_bytes: usize,
    /// Identifiers of 16 bytes each, one after another; none but for the kinds
    /// that say so.
    pub ids: *const u8,
    pub id_count: u32,
    /// An `EMUELLA_J2K_METADATA_*` value.
    pub kind: u8,
    pub reserved_bytes: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// The JP2 or JPH file to write around a codestream.
pub struct EmuellaJ2kFileOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// `EMUELLA_J2K_FORMAT_JP2` or `EMUELLA_J2K_FORMAT_JPH`.
    pub format: u8,
    /// An `EMUELLA_J2K_FILE_COLOR_*` value.
    pub color: u8,
    /// One to write `capture` as the capture resolution, or zero.
    pub has_capture_resolution: u8,
    /// One to write `display` as the default display resolution, or zero.
    pub has_display_resolution: u8,
    /// Channel definitions, or zero for channels that are the colours in order.
    pub channel_count: u32,
    /// The ICC profile, for a colour that has one.
    pub icc_profile: *const u8,
    pub icc_profile_bytes: usize,
    /// A header for the codestream to agree with, or null.
    pub header: *const EmuellaJ2kFileImageHeaderV0,
    /// A palette, or null for channels that are the components in order.
    pub palette: *const EmuellaJ2kFilePaletteV0,
    pub channels: *const EmuellaJ2kFileChannelDefinitionV0,
    /// Metadata boxes, in order.
    pub metadata: *const EmuellaJ2kFileMetadataV0,
    pub metadata_count: u32,
    pub reserved_word: u32,
    /// The capture resolution; all zero without `has_capture_resolution`.
    pub capture: EmuellaJ2kGridResolutionV0,
    /// The display resolution; all zero without `has_display_resolution`.
    pub display: EmuellaJ2kGridResolutionV0,
    /// ColourPrimaries, for a colour of code points. This and the fields after
    /// it are zero for any other.
    pub primaries: u16,
    /// TransferCharacteristics, for a colour of code points.
    pub transfer: u16,
    /// MatrixCoefficients, for a colour of code points.
    pub matrix: u16,
    /// VideoFullRangeFlag, zero or one, for a colour of code points.
    pub full_range: u8,
    pub color_reserved_byte: u8,
}

/// A writer callback takes `length` bytes that belong at `offset`, all of them.
/// Any non-zero return ends the writing with `EMUELLA_J2K_STATUS_WRITER_IO`.
pub type EmuellaJ2kWriteFn = Option<
    unsafe extern "C" fn(
        context: *mut c_void,
        offset: u64,
        bytes: *const u8,
        length: usize,
    ) -> EmuellaJ2kStatus,
>;

#[repr(C)]
#[derive(Clone, Copy)]
/// Consumer-owned writer, borrowed for one call.
pub struct EmuellaJ2kWriterV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub context: *mut c_void,
    pub write: EmuellaJ2kWriteFn,
    /// Most bytes to pass at once, or zero for
    /// `EMUELLA_J2K_ENCODED_DEFAULT_PIECE_BYTES`.
    pub max_piece_bytes: usize,
}

/// A codestream or file that was encoded, or read from a JPX file, immutable and
/// owned by the library.
pub enum EmuellaJ2kEncoded {}

pub(crate) struct EncodedState {
    pub(crate) bytes: Vec<u8>,
}

/// Plain data that a caller may lend as an array: any initialised bytes are a
/// value of it.
pub(crate) trait ForeignData: Copy {}
impl ForeignData for u8 {}
impl ForeignData for u16 {}
impl ForeignData for u32 {}
impl ForeignData for u64 {}
impl ForeignData for i64 {}
impl ForeignData for EmuellaJ2kEncodeStepV0 {}
impl ForeignData for EmuellaJ2kPrecinctV0 {}
impl ForeignData for EmuellaJ2kEncodeVolumeV0 {}
impl ForeignData for EmuellaJ2kEncodeTileProgressionV0 {}
impl ForeignData for EmuellaJ2kEncodeCommentV0 {}
impl ForeignData for EmuellaJ2kSampleFormatV0 {}
impl ForeignData for EmuellaJ2kFileChannelSourceV0 {}
impl ForeignData for EmuellaJ2kFileChannelDefinitionV0 {}
impl ForeignData for EmuellaJ2kFileMetadataV0 {}

/// One synchronous call. Every foreign borrow is of this value, which the
/// export's operation owns, so none can outlive the call.
pub(crate) struct ForeignCall;

impl ForeignCall {
    /// # Safety
    /// For a non-null aligned `pointer` and a non-zero `count` that fits the address space, the
    /// caller supplies `count` readable, initialised values that nothing writes during the call.
    pub(crate) unsafe fn slice<T: ForeignData>(
        &self,
        pointer: *const T,
        count: usize,
        name: &'static str,
    ) -> Result<&[T], AbiFailure> {
        if count == 0 {
            return Ok(&[]);
        }
        if pointer.is_null() || !(pointer as usize).is_multiple_of(align_of::<T>()) {
            return Err(AbiFailure::invalid(format!(
                "{name} must be non-null and aligned for a non-zero count"
            )));
        }
        check_extent(pointer as usize, count, size_of::<T>(), name)?;
        // SAFETY: the caller contract supplies `count` consecutive initialised
        // values at `pointer`, readable and unwritten for the synchronous call.
        // Null, alignment, the size limit of a slice and address wrap-around
        // were checked. Every bit pattern of a `ForeignData` type is a value.
        // The borrow is of `self`, which the call owns, so it ends with it.
        Ok(unsafe { slice::from_raw_parts(pointer, count) })
    }

    /// As [`Self::slice`], for a count that a structure holds and a bound that
    /// is checked before anything is read.
    ///
    /// # Safety
    /// As [`Self::slice`] where `count` is within `maximum`.
    pub(crate) unsafe fn bounded<T: ForeignData>(
        &self,
        pointer: *const T,
        count: u32,
        maximum: u32,
        name: &'static str,
    ) -> Result<&[T], AbiFailure> {
        // SAFETY: The caller supplies the array where its count is admitted.
        unsafe { self.slice(pointer, admitted(count, maximum, name)?, name) }
    }
}

/// An empty list with room for `count` values.
pub(crate) fn list_of<T>(count: usize, name: &'static str) -> Result<Vec<T>, AbiFailure> {
    let mut list = Vec::new();
    list.try_reserve_exact(count)
        .map_err(|_| AbiFailure::allocation(format!("{name} allocation failed")))?;
    Ok(list)
}

/// The list of `values`, or the first failure among them.
pub(crate) fn listed<T>(
    values: impl ExactSizeIterator<Item = Result<T, AbiFailure>>,
    name: &'static str,
) -> Result<Vec<T>, AbiFailure> {
    let mut list = list_of(values.len(), name)?;
    for value in values {
        list.push(value?);
    }
    Ok(list)
}

fn admitted(count: u32, maximum: u32, name: &'static str) -> Result<usize, AbiFailure> {
    if count > maximum {
        return Err(AbiFailure::invalid(format!(
            "{name} has {count} values, and at most {maximum} are admitted"
        )));
    }
    usize::try_from(count).map_err(|_| AbiFailure::invalid(format!("{name} is too large")))
}

/// Check that `count` values `stride` bytes apart fit in the address space.
pub(crate) fn check_extent(
    address: usize,
    count: usize,
    stride: usize,
    name: &'static str,
) -> Result<(), AbiFailure> {
    count
        .checked_mul(stride)
        .filter(|bytes| isize::try_from(*bytes).is_ok())
        .and_then(|bytes| address.checked_add(bytes))
        .map(|_| ())
        .ok_or_else(|| AbiFailure::invalid(format!("{name} exceeds the address space")))
}

/// An input structure that starts with an [`AbiHeader`].
pub(crate) trait Versioned: Copy {
    const NAME: &'static str;
    /// The structure as it was first declared: itself, or one that ends sooner.
    type First: Copy + Into<Self>;
    /// The size that the caller states.
    fn stated_size(&self) -> usize;
    /// Check the fields that must be zero.
    fn reserved_are_zero(&self) -> bool;
}

macro_rules! input_structure {
    ($type:ty, $name:literal, |$value:ident| $reserved:expr) => {
        input_structure!($type, $type, $name, |$value| $reserved);
    };
    ($type:ty, $first:ty, $name:literal, |$value:ident| $reserved:expr) => {
        impl Versioned for $type {
            const NAME: &'static str = $name;
            type First = $first;
            fn stated_size(&self) -> usize {
                self.struct_size
            }
            fn reserved_are_zero(&self) -> bool {
                let $value = self;
                $value.reserved == 0 && $reserved
            }
        }
    };
}

pub(crate) use input_structure;

/// Declare a private structure of the fields that a grown one first had, and
/// what the fields that were added are without them.
macro_rules! first_version {
    (
        $first:ident of $whole:ident { $($field:ident: $type:ty,)* }
        then $next:ident: $next_value:expr, $($added:ident: $value:expr,)*
    ) => {
        #[repr(C)]
        #[derive(Clone, Copy)]
        pub(crate) struct $first {
            $($field: $type,)*
        }

        impl From<$first> for $whole {
            fn from(first: $first) -> Self {
                Self {
                    $($field: first.$field,)*
                    $next: $next_value,
                    $($added: $value,)*
                }
            }
        }

        const _: () = {
            $(assert!(offset_of!($first, $field) == offset_of!($whole, $field));)*
            assert!(size_of::<$first>() == offset_of!($whole, $next));
            assert!(align_of::<$first>() == align_of::<$whole>());
        };
    };
}

first_version! {
    EncodeComponentFirst of EmuellaJ2kEncodeComponentV0 {
        struct_size: usize,
        abi_version: u32,
        reserved: u32,
        samples: *const u8,
        sample_bytes: usize,
        stride_bytes: usize,
        step_bytes: usize,
        coding: *const EmuellaJ2kEncodeCodingV0,
        steps: *const EmuellaJ2kEncodeStepV0,
        step_count: u32,
        bits_per_sample: u8,
        is_signed: u8,
        big_endian: u8,
        horizontal_separation: u8,
        vertical_separation: u8,
        quantization: u8,
        has_guard_bits: u8,
        guard_bits: u8,
        reserved_word: u32,
    }
    then region_mask: ptr::null(),
    region_mask_bytes: 0,
    region_mask_stride_bytes: 0,
    region_x: 0,
    region_y: 0,
    region_width: 0,
    region_height: 0,
    region: EMUELLA_J2K_REGION_NONE,
    region_reserved_bytes: [0; 7],
}

first_version! {
    EncodeOptionsFirst of EmuellaJ2kEncodeOptionsV0 {
        struct_size: usize,
        abi_version: u32,
        reserved: u32,
        coding: *const EmuellaJ2kEncodeCodingV0,
        tile_width: u32,
        tile_height: u32,
        tile_x_origin: u32,
        tile_y_origin: u32,
        progression: u8,
        component_transform: u8,
        tile_parts: u8,
        reserved_bytes: [u8; 5],
    }
    then frame_rate_frames: 0,
    frame_rate_seconds: 0,
    profile: EMUELLA_J2K_PROFILE_UNRESTRICTED,
    profile_reserved_bytes: [0; 7],
}

first_version! {
    EncodeMarkersFirst of EmuellaJ2kEncodeMarkersV0 {
        struct_size: usize,
        abi_version: u32,
        reserved: u32,
        progression_volumes: *const EmuellaJ2kEncodeVolumeV0,
        tile_progressions: *const EmuellaJ2kEncodeTileProgressionV0,
        comments: *const EmuellaJ2kEncodeCommentV0,
        layer_values: *const u64,
        progression_volume_count: u32,
        tile_progression_count: u32,
        comment_count: u32,
        layer_count: u32,
        layers: u8,
        start_of_packet: u8,
        end_of_packet_header: u8,
        tile_part_lengths: u8,
        packet_lengths: u8,
        packet_headers: u8,
        reserved_bytes: [u8; 2],
    }
    then part2: ptr::null(),
}

first_version! {
    FileOptionsFirst of EmuellaJ2kFileOptionsV0 {
        struct_size: usize,
        abi_version: u32,
        reserved: u32,
        format: u8,
        color: u8,
        has_capture_resolution: u8,
        has_display_resolution: u8,
        channel_count: u32,
        icc_profile: *const u8,
        icc_profile_bytes: usize,
        header: *const EmuellaJ2kFileImageHeaderV0,
        palette: *const EmuellaJ2kFilePaletteV0,
        channels: *const EmuellaJ2kFileChannelDefinitionV0,
        metadata: *const EmuellaJ2kFileMetadataV0,
        metadata_count: u32,
        reserved_word: u32,
        capture: EmuellaJ2kGridResolutionV0,
        display: EmuellaJ2kGridResolutionV0,
    }
    then primaries: 0,
    transfer: 0,
    matrix: 0,
    full_range: 0,
    color_reserved_byte: 0,
}

input_structure!(EmuellaJ2kEncodeCodingV0, "coding", |_value| true);
input_structure!(
    EmuellaJ2kEncodeComponentV0,
    EncodeComponentFirst,
    "component",
    |value| value.reserved_word == 0 && value.region_reserved_bytes == [0; 7]
);
input_structure!(EmuellaJ2kEncodeImageV0, "image", |value| {
    value.reserved_word == 0
});
input_structure!(
    EmuellaJ2kEncodeOptionsV0,
    EncodeOptionsFirst,
    "options",
    |value| value.reserved_bytes == [0; 5] && value.profile_reserved_bytes == [0; 7]
);
input_structure!(
    EmuellaJ2kEncodeMarkersV0,
    EncodeMarkersFirst,
    "markers",
    |value| value.reserved_bytes == [0; 2]
);
input_structure!(EmuellaJ2kEncodeControlV0, "control", |value| {
    value.reserved_word == 0
});
input_structure!(EmuellaJ2kFileImageHeaderV0, "header", |value| {
    value.reserved_word == 0
});
input_structure!(EmuellaJ2kFilePaletteV0, "palette", |value| {
    value.reserved_word == 0
});
input_structure!(
    EmuellaJ2kFileOptionsV0,
    FileOptionsFirst,
    "file",
    |value| value.reserved_word == 0 && value.color_reserved_byte == 0
);
input_structure!(EmuellaJ2kWriterV0, "writer", |_value| true);

/// # Safety
/// For a non-null aligned pointer, the caller supplies a readable, initialised
/// size/version prefix and as much of the structure as it states.
pub(crate) unsafe fn versioned<T: Versioned>(pointer: *const T) -> Result<T, AbiFailure> {
    // SAFETY: The caller supplies initialised input storage for the prefix.
    let header = unsafe { checked_read(pointer.cast::<AbiHeader>(), T::NAME) }?;
    let first_size = size_of::<T::First>();
    // A size between two versions is of a structure that no header declared.
    let minimum = if header.struct_size == first_size {
        first_size
    } else {
        size_of::<T>()
    };
    validate_header(header.struct_size, header.abi_version, minimum).map_err(|failure| {
        AbiFailure {
            message: format!("{}: {}", T::NAME, failure.message),
            ..failure
        }
    })?;
    let value: T = if header.struct_size == first_size {
        // SAFETY: The caller supplies the structure that the prefix states, the first one.
        unsafe { checked_read(pointer.cast::<T::First>(), T::NAME) }?.into()
    } else {
        // SAFETY: The caller supplies the structure that the prefix states, the whole one.
        unsafe { checked_read(pointer, T::NAME) }?
    };
    require(value.reserved_are_zero(), || {
        format!("{} reserved fields must be zero", T::NAME)
    })?;
    Ok(value)
}

/// # Safety
/// As [`versioned`] for a non-null pointer.
pub(crate) unsafe fn optional<T: Versioned>(pointer: *const T) -> Result<Option<T>, AbiFailure> {
    if pointer.is_null() {
        return Ok(None);
    }
    // SAFETY: The caller supplies the structure of a non-null pointer.
    unsafe { versioned(pointer) }.map(Some)
}

/// Read `count` structures that lie one after another, each as large as the
/// first says.
///
/// # Safety
/// Where `count` is within `maximum`, the caller supplies that many structures,
/// each as [`versioned`] and `struct_size` bytes after the one before.
pub(crate) unsafe fn versioned_array<T: Versioned>(
    pointer: *const T,
    count: u32,
    maximum: u32,
    name: &'static str,
) -> Result<Vec<T>, AbiFailure> {
    let count = admitted(count, maximum, name)?;
    let mut values = list_of(count, name)?;
    let mut stride = 0;
    for index in 0..count {
        // The first structure's size, which its own read checks, says how far
        // apart they are.
        if index == 1 {
            check_extent(pointer as usize, count, stride, name)?;
        }
        let pointer = pointer.wrapping_byte_add(index * stride);
        // SAFETY: The caller supplies `count` structures, each as large as the first says, and
        // their extent fits the address space.
        let value = unsafe { versioned(pointer) }?;
        if index == 0 {
            stride = value.stated_size();
        }
        require(value.stated_size() == stride, || {
            format!("{name} must have one struct_size")
        })?;
        values.push(value);
    }
    Ok(values)
}

pub(crate) fn require(condition: bool, message: impl FnOnce() -> String) -> Result<(), AbiFailure> {
    if condition {
        Ok(())
    } else {
        Err(AbiFailure::invalid(message()))
    }
}

pub(crate) fn unknown(name: &'static str) -> AbiFailure {
    AbiFailure::invalid(format!("{name} is not a known value"))
}

pub(crate) fn flag(value: u8, name: &'static str) -> Result<bool, AbiFailure> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(AbiFailure::invalid(format!("{name} must be zero or one"))),
    }
}

fn progression(value: u8) -> Result<ProgressionOrder, AbiFailure> {
    Ok(match value {
        EMUELLA_J2K_PROGRESSION_LRCP => ProgressionOrder::Lrcp,
        EMUELLA_J2K_PROGRESSION_RLCP => ProgressionOrder::Rlcp,
        EMUELLA_J2K_PROGRESSION_RPCL => ProgressionOrder::Rpcl,
        EMUELLA_J2K_PROGRESSION_PCRL => ProgressionOrder::Pcrl,
        EMUELLA_J2K_PROGRESSION_CPRL => ProgressionOrder::Cprl,
        _ => return Err(unknown("progression")),
    })
}

fn code_block_style(bits: u8) -> Result<GeneralEncodeCodeBlockStyle, AbiFailure> {
    let mut rest = bits;
    let mut style = GeneralEncodeCodeBlockStyle::NONE;
    for (bit, value) in [
        (
            EMUELLA_J2K_CODE_BLOCK_BYPASS,
            GeneralEncodeCodeBlockStyle::BYPASS,
        ),
        (
            EMUELLA_J2K_CODE_BLOCK_RESET_CONTEXTS,
            GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
        ),
        (
            EMUELLA_J2K_CODE_BLOCK_TERMINATE_EACH_PASS,
            GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
        ),
        (
            EMUELLA_J2K_CODE_BLOCK_VERTICALLY_CAUSAL,
            GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
        ),
        (
            EMUELLA_J2K_CODE_BLOCK_PREDICTABLE_TERMINATION,
            GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
        ),
        (
            EMUELLA_J2K_CODE_BLOCK_SEGMENTATION_SYMBOLS,
            GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
        ),
    ] {
        if rest & bit != 0 {
            style = style.with(value);
            rest &= !bit;
        }
    }
    if rest != 0 {
        return Err(unknown("code_block_style"));
    }
    Ok(style)
}

fn block_coder(coder: u8, ht_passes: u8) -> Result<GeneralEncodeBlockCoder, AbiFailure> {
    let passes = match ht_passes {
        EMUELLA_J2K_HT_PASSES_CLEANUP => GeneralEncodeHtPasses::Cleanup,
        EMUELLA_J2K_HT_PASSES_REFINEMENT => GeneralEncodeHtPasses::Refinement,
        _ => return Err(unknown("ht_passes")),
    };
    Ok(match coder {
        EMUELLA_J2K_BLOCK_CODER_CLASSIC => {
            require(ht_passes == 0, || {
                "ht_passes must be zero for the classic coder".into()
            })?;
            GeneralEncodeBlockCoder::Classic
        }
        EMUELLA_J2K_BLOCK_CODER_HIGH_THROUGHPUT => GeneralEncodeBlockCoder::HighThroughput(passes),
        EMUELLA_J2K_BLOCK_CODER_MIXED => GeneralEncodeBlockCoder::Mixed(passes),
        _ => return Err(unknown("block_coder")),
    })
}

/// # Safety
/// As [`versioned`] for a non-null pointer, and for the precincts it names.
unsafe fn read_coding(
    call: &ForeignCall,
    pointer: *const EmuellaJ2kEncodeCodingV0,
) -> Result<Option<GeneralEncodeCoding>, AbiFailure> {
    // SAFETY: The caller supplies the coding structure of a non-null pointer.
    let Some(raw) = unsafe { optional(pointer) }? else {
        return Ok(None);
    };
    let mut coding = GeneralEncodeOptions::default().coding();
    let mut precincts = coding.precinct_exponents;
    // SAFETY: The caller supplies the precincts that the coding structure counts.
    let given = unsafe {
        call.bounded(
            raw.precincts,
            u32::from(raw.precinct_count),
            33,
            "precincts",
        )
    }?;
    for (precinct, given) in precincts.iter_mut().zip(given) {
        *precinct = (given.width_exponent, given.height_exponent);
    }
    coding = coding
        .with_decomposition_levels(raw.decomposition_levels)
        .with_code_block_exponents(
            raw.code_block_width_exponent,
            raw.code_block_height_exponent,
        )
        .with_code_block_style(code_block_style(raw.code_block_style)?)
        .with_block_coder(block_coder(raw.block_coder, raw.ht_passes)?)
        .with_precinct_exponents(precincts);
    Ok(Some(coding))
}

/// A caller's component, with what the facade borrows from it.
struct ComponentInput<'call> {
    raw: EmuellaJ2kEncodeComponentV0,
    samples: &'call [u8],
    mask: &'call [u8],
    steps: Vec<GeneralEncodeStep>,
    coding: Option<GeneralEncodeCoding>,
}

impl ComponentInput<'_> {
    fn region(&self) -> Result<Option<GeneralEncodeRegion<'_>>, AbiFailure> {
        let raw = &self.raw;
        let rectangle = [
            raw.region_x,
            raw.region_y,
            raw.region_width,
            raw.region_height,
        ];
        let no_mask = raw.region_mask.is_null()
            && (raw.region_mask_bytes, raw.region_mask_stride_bytes) == (0, 0);
        let (region, unused) = match raw.region {
            EMUELLA_J2K_REGION_NONE => (None, no_mask && rectangle == [0; 4]),
            EMUELLA_J2K_REGION_RECTANGLE => (
                Some(GeneralEncodeRegion::Rectangle {
                    x: raw.region_x,
                    y: raw.region_y,
                    width: raw.region_width,
                    height: raw.region_height,
                }),
                no_mask,
            ),
            EMUELLA_J2K_REGION_MASK => (
                Some(GeneralEncodeRegion::Mask {
                    samples: self.mask,
                    stride_bytes: raw.region_mask_stride_bytes,
                }),
                rectangle == [0; 4],
            ),
            _ => return Err(unknown("region")),
        };
        require(unused, || {
            "region fields that its kind does not use must be zero".into()
        })?;
        Ok(region)
    }

    fn component(&self) -> Result<GeneralEncodeComponent<'_>, AbiFailure> {
        let raw = &self.raw;
        let quantization = match raw.quantization {
            EMUELLA_J2K_QUANTIZATION_REVERSIBLE => {
                require(self.steps.is_empty(), || {
                    "a reversible component has no steps".into()
                })?;
                GeneralEncodeQuantization::Reversible
            }
            EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED => {
                let [step] = self.steps[..] else {
                    return Err(AbiFailure::invalid(
                        "scalar derived quantisation has one step",
                    ));
                };
                GeneralEncodeQuantization::ScalarDerived(step)
            }
            EMUELLA_J2K_QUANTIZATION_SCALAR_EXPOUNDED => {
                GeneralEncodeQuantization::ScalarExpounded(&self.steps)
            }
            _ => return Err(unknown("quantization")),
        };
        let mut component = GeneralEncodeComponent::new(
            raw.bits_per_sample,
            flag(raw.is_signed, "is_signed")?,
            self.samples,
            raw.stride_bytes,
        )
        .with_separation(
            raw.horizontal_separation.max(1),
            raw.vertical_separation.max(1),
        )
        .with_big_endian(flag(raw.big_endian, "big_endian")?)
        .with_quantization(quantization);
        if raw.step_bytes != 0 {
            component = component.with_step_bytes(raw.step_bytes);
        }
        if flag(raw.has_guard_bits, "has_guard_bits")? {
            component = component.with_guard_bits(raw.guard_bits);
        } else {
            require(raw.guard_bits == 0, || {
                "guard_bits must be zero without has_guard_bits".into()
            })?;
        }
        if let Some(coding) = &self.coding {
            component = component.with_coding(coding);
        }
        if let Some(region) = self.region()? {
            component = component.with_region(region);
        }
        Ok(component)
    }
}

/// A caller's image.
pub(crate) struct ImageInput<'call> {
    raw: EmuellaJ2kEncodeImageV0,
    components: Vec<ComponentInput<'call>>,
}

impl ImageInput<'_> {
    /// Call `operation` with the facade's description of the image.
    pub(crate) fn with<R>(
        &self,
        operation: impl FnOnce(&GeneralEncodeImage<'_>) -> Result<R, AbiFailure>,
    ) -> Result<R, AbiFailure> {
        let components = listed(
            self.components.iter().map(ComponentInput::component),
            "components",
        )?;
        operation(
            &GeneralEncodeImage::new(self.raw.width, self.raw.height, &components)
                .with_origin(self.raw.x_origin, self.raw.y_origin),
        )
    }
}

fn step(raw: &EmuellaJ2kEncodeStepV0) -> Result<GeneralEncodeStep, AbiFailure> {
    require(raw.reserved_byte == 0, || {
        "step reserved field must be zero".into()
    })?;
    GeneralEncodeStep::new(raw.exponent, raw.mantissa).map_err(|error| {
        AbiFailure::invalid(match error {
            GeneralEncodeStepError::ExponentOutOfRange { exponent } => {
                format!("step exponent {exponent} exceeds 31")
            }
            GeneralEncodeStepError::MantissaOutOfRange { mantissa } => {
                format!("step mantissa {mantissa} exceeds 2047")
            }
            _ => "step is out of range".into(),
        })
    })
}

/// # Safety
/// As [`versioned`], for the image, each component, and the steps, coding, mask
/// and (when `with_samples`) samples that a component names.
pub(crate) unsafe fn read_image<'call>(
    call: &'call ForeignCall,
    pointer: *const EmuellaJ2kEncodeImageV0,
    with_samples: bool,
) -> Result<ImageInput<'call>, AbiFailure> {
    // SAFETY: The caller supplies the image structure.
    let raw = unsafe { versioned(pointer) }?;
    // SAFETY: The caller supplies `component_count` structures, each as large as the first says.
    let given = unsafe {
        versioned_array(
            raw.components,
            raw.component_count,
            EMUELLA_J2K_ENCODE_MAX_COMPONENTS,
            "components",
        )
    }?;
    let mut components = list_of(given.len(), "components")?;
    for component in given {
        let samples = if with_samples {
            // SAFETY: The caller supplies `sample_bytes` initialised bytes for the call.
            unsafe { call.slice(component.samples, component.sample_bytes, "samples") }?
        } else {
            &[]
        };
        // SAFETY: The caller supplies `region_mask_bytes` initialised bytes for the call.
        let mask = unsafe {
            call.slice(
                component.region_mask,
                component.region_mask_bytes,
                "region_mask",
            )
        }?;
        // SAFETY: The caller supplies the steps that the component counts.
        let steps = unsafe {
            call.bounded(
                component.steps,
                component.step_count,
                EMUELLA_J2K_ENCODE_MAX_SUB_BANDS,
                "steps",
            )
        }?;
        components.push(ComponentInput {
            raw: component,
            samples,
            mask,
            steps: listed(steps.iter().map(step), "steps")?,
            // SAFETY: The caller supplies the coding structure of a non-null pointer.
            coding: unsafe { read_coding(call, component.coding) }?,
        });
    }
    Ok(ImageInput { raw, components })
}

/// # Safety
/// As [`versioned`] for a non-null pointer, and for the coding it names.
pub(crate) unsafe fn read_options(
    call: &ForeignCall,
    pointer: *const EmuellaJ2kEncodeOptionsV0,
) -> Result<GeneralEncodeOptions, AbiFailure> {
    let mut options = GeneralEncodeOptions::default();
    // SAFETY: The caller supplies the options structure of a non-null pointer.
    let Some(raw) = unsafe { optional(pointer) }? else {
        return Ok(options);
    };
    // SAFETY: The caller supplies the coding structure of a non-null pointer.
    if let Some(coding) = unsafe { read_coding(call, raw.coding) }? {
        let (width, height) = coding.code_block_exponents;
        options = options
            .with_decomposition_levels(coding.decomposition_levels)
            .with_code_block_exponents(width, height)
            .with_code_block_style(coding.code_block_style)
            .with_block_coder(coding.block_coder)
            .with_precinct_exponents(coding.precinct_exponents);
    }
    if (raw.tile_width, raw.tile_height) != (0, 0) {
        options = options.with_tile_size(raw.tile_width, raw.tile_height);
    }
    Ok(options
        .with_tile_origin(raw.tile_x_origin, raw.tile_y_origin)
        .with_progression(progression(raw.progression)?)
        .with_component_transform(flag(raw.component_transform, "component_transform")?)
        .with_tile_parts(match raw.tile_parts {
            EMUELLA_J2K_TILE_PARTS_SINGLE => GeneralEncodeTileParts::Single,
            EMUELLA_J2K_TILE_PARTS_BY_RESOLUTION => GeneralEncodeTileParts::ByResolution,
            EMUELLA_J2K_TILE_PARTS_BY_COMPONENT => GeneralEncodeTileParts::ByComponent,
            _ => return Err(unknown("tile_parts")),
        })
        .with_profile(profile(&raw)?))
}

fn profile(raw: &EmuellaJ2kEncodeOptionsV0) -> Result<GeneralEncodeProfile, AbiFailure> {
    let rate = GeneralEncodeFrameRate::new(raw.frame_rate_frames, raw.frame_rate_seconds);
    Ok(match raw.profile {
        EMUELLA_J2K_PROFILE_UNRESTRICTED => {
            require(rate == GeneralEncodeFrameRate::new(0, 0), || {
                "a frame rate without a cinema profile must be zero".into()
            })?;
            GeneralEncodeProfile::Unrestricted
        }
        EMUELLA_J2K_PROFILE_CINEMA_2K => GeneralEncodeProfile::Cinema2k(rate),
        EMUELLA_J2K_PROFILE_CINEMA_4K => GeneralEncodeProfile::Cinema4k(rate),
        _ => return Err(unknown("profile")),
    })
}

/// The values of the quality layers, of the type that each kind has.
enum LayersInput<'call> {
    One,
    Passes(Vec<u8>),
    Bytes(&'call [u64]),
    MillibitsPerSample(Vec<u32>),
    PsnrMillidecibels(Vec<u32>),
}

impl<'call> LayersInput<'call> {
    fn new(kind: u8, values: &'call [u64]) -> Result<Self, AbiFailure> {
        fn narrow<T: TryFrom<u64>>(values: &[u64]) -> Result<Vec<T>, AbiFailure> {
            let narrowed = values.iter().map(|value| {
                T::try_from(*value)
                    .map_err(|_| AbiFailure::invalid("a layer value is out of range"))
            });
            listed(narrowed, "layer_values")
        }
        Ok(match kind {
            EMUELLA_J2K_LAYERS_ONE => {
                require(values.is_empty(), || {
                    "one layer of everything has no layer values".into()
                })?;
                Self::One
            }
            EMUELLA_J2K_LAYERS_PASSES => Self::Passes(narrow(values)?),
            EMUELLA_J2K_LAYERS_BYTES => Self::Bytes(values),
            EMUELLA_J2K_LAYERS_MILLIBITS_PER_SAMPLE => Self::MillibitsPerSample(narrow(values)?),
            EMUELLA_J2K_LAYERS_PSNR_MILLIDECIBELS => Self::PsnrMillidecibels(narrow(values)?),
            _ => return Err(unknown("layers")),
        })
    }

    fn layers(&self) -> GeneralEncodeLayers<'_> {
        match self {
            Self::One => GeneralEncodeLayers::One,
            Self::Passes(values) => GeneralEncodeLayers::Passes(values),
            Self::Bytes(values) => GeneralEncodeLayers::Bytes(values),
            Self::MillibitsPerSample(values) => GeneralEncodeLayers::MillibitsPerSample(values),
            Self::PsnrMillidecibels(values) => GeneralEncodeLayers::PsnrMillidecibels(values),
        }
    }
}

/// A caller's markers and quality layers.
pub(crate) struct MarkersInput<'call> {
    raw: EmuellaJ2kEncodeMarkersV0,
    volumes: Vec<GeneralEncodeVolume>,
    tiles: Vec<(u16, Vec<GeneralEncodeVolume>)>,
    comments: Vec<GeneralEncodeComment<'call>>,
    layers: LayersInput<'call>,
    part2: Part2Input<'call>,
}

impl MarkersInput<'_> {
    /// Call `operation` with the facade's description of the markers.
    pub(crate) fn with<R>(
        input: Option<&Self>,
        operation: impl FnOnce(&GeneralEncodeMarkers<'_>) -> Result<R, AbiFailure>,
    ) -> Result<R, AbiFailure> {
        let Some(input) = input else {
            return operation(&GeneralEncodeMarkers::default());
        };
        let raw = &input.raw;
        let tiles = input
            .tiles
            .iter()
            .map(|(tile, volumes)| Ok(GeneralEncodeTileProgression::new(*tile, volumes)));
        let tiles = listed(tiles, "tile_progressions")?;
        let markers = GeneralEncodeMarkers::default()
            .with_progression_volumes(&input.volumes)
            .with_tile_progressions(&tiles)
            .with_comments(&input.comments)
            .with_quality_layers(input.layers.layers())
            .with_start_of_packet(flag(raw.start_of_packet, "start_of_packet")?)
            .with_end_of_packet_header(flag(raw.end_of_packet_header, "end_of_packet_header")?)
            .with_tile_part_lengths(flag(raw.tile_part_lengths, "tile_part_lengths")?)
            .with_packet_lengths(flag(raw.packet_lengths, "packet_lengths")?)
            .with_packet_headers(match raw.packet_headers {
                EMUELLA_J2K_PACKET_HEADERS_BIT_STREAM => GeneralEncodePacketHeaders::BitStream,
                EMUELLA_J2K_PACKET_HEADERS_MAIN_HEADER => GeneralEncodePacketHeaders::MainHeader,
                EMUELLA_J2K_PACKET_HEADERS_TILE_PART_HEADERS => {
                    GeneralEncodePacketHeaders::TilePartHeaders
                }
                _ => return Err(unknown("packet_headers")),
            });
        input
            .part2
            .with(|part2| operation(&markers.with_part2(*part2)))
    }
}

fn volumes(raw: &[EmuellaJ2kEncodeVolumeV0]) -> Result<Vec<GeneralEncodeVolume>, AbiFailure> {
    let volumes = raw.iter().map(|raw| {
        require(raw.reserved_byte == 0 && raw.reserved_short == 0, || {
            "volume reserved fields must be zero".into()
        })?;
        Ok(GeneralEncodeVolume::new(progression(raw.progression)?)
            .with_resolutions(raw.first_resolution, raw.end_resolution)
            .with_components(raw.first_component, raw.end_component)
            .with_end_layer(raw.end_layer))
    });
    listed(volumes, "volumes")
}

/// # Safety
/// As [`versioned`] for a non-null pointer, and for the arrays it names and
/// those that their values name.
pub(crate) unsafe fn read_markers<'call>(
    call: &'call ForeignCall,
    pointer: *const EmuellaJ2kEncodeMarkersV0,
) -> Result<Option<MarkersInput<'call>>, AbiFailure> {
    // SAFETY: The caller supplies the markers structure of a non-null pointer.
    let Some(raw) = unsafe { optional(pointer) }? else {
        return Ok(None);
    };
    // Entries for different tiles may name one array, so the caller's memory
    // does not bound the volumes. This count does.
    let mut room = EMUELLA_J2K_ENCODE_MAX_VOLUMES;
    // SAFETY: The caller supplies the volumes that the structure counts.
    let image = unsafe {
        call.bounded(
            raw.progression_volumes,
            raw.progression_volume_count,
            room,
            "progression_volumes",
        )
    }?;
    room -= raw.progression_volume_count;
    // SAFETY: The caller supplies the tile progressions that the structure counts.
    let entries = unsafe {
        call.bounded(
            raw.tile_progressions,
            raw.tile_progression_count,
            65_535,
            "tile_progressions",
        )
    }?;
    let mut tiles = list_of(entries.len(), "tile_progressions")?;
    for entry in entries {
        require(entry.reserved_short == 0, || {
            "tile progression reserved field must be zero".into()
        })?;
        // SAFETY: The caller supplies the volumes that the entry counts.
        let given =
            unsafe { call.bounded(entry.volumes, entry.volume_count, room, "tile volumes") }?;
        room -= entry.volume_count;
        tiles.push((entry.tile, volumes(given)?));
    }
    // SAFETY: The caller supplies the comments that the structure counts.
    let given = unsafe { call.bounded(raw.comments, raw.comment_count, 65_535, "comments") }?;
    let mut comments = list_of(given.len(), "comments")?;
    for comment in given {
        require(comment.reserved_bytes == [0; 7], || {
            "comment reserved fields must be zero".into()
        })?;
        // SAFETY: The caller supplies the initialised bytes that the comment counts.
        let data = unsafe { call.slice(comment.data, comment.data_bytes, "comment data") }?;
        comments.push(match comment.kind {
            EMUELLA_J2K_COMMENT_BINARY => GeneralEncodeComment::Binary(data),
            EMUELLA_J2K_COMMENT_LATIN => GeneralEncodeComment::Latin(data),
            _ => return Err(unknown("comment kind")),
        });
    }
    // SAFETY: The caller supplies the layer values that the structure counts.
    let values =
        unsafe { call.bounded(raw.layer_values, raw.layer_count, 65_535, "layer_values") }?;
    Ok(Some(MarkersInput {
        raw,
        volumes: volumes(image)?,
        tiles,
        comments,
        layers: LayersInput::new(raw.layers, values)?,
        // SAFETY: The caller supplies the extensions of a non-null pointer and what they name.
        part2: unsafe { read_part2(call, raw.part2) }?,
    }))
}

/// # Safety
/// As [`versioned`] for a non-null pointer.
pub(crate) unsafe fn read_control<'call>(
    pointer: *const EmuellaJ2kEncodeControlV0,
) -> Result<GeneralEncodeControl<'call>, AbiFailure> {
    let mut control = GeneralEncodeControl::default();
    // SAFETY: The caller supplies the control structure of a non-null pointer.
    let Some(raw) = unsafe { optional(pointer) }? else {
        return Ok(control);
    };
    if raw.max_working_bytes != 0 {
        control = control.with_max_working_bytes(raw.max_working_bytes);
    }
    if raw.max_output_bytes != 0 {
        control = control.with_max_output_bytes(raw.max_output_bytes);
    }
    if raw.max_threads != 0 {
        control = control.with_max_threads(usize::try_from(raw.max_threads).unwrap_or(usize::MAX));
    }
    Ok(control)
}

fn sample_formats(raw: &[EmuellaJ2kSampleFormatV0]) -> Result<Vec<SampleFormat>, AbiFailure> {
    let formats = raw.iter().map(|format| {
        let bytes = usize::from(format.bits_per_sample.div_ceil(8));
        Ok(SampleFormat {
            bits_per_sample: format.bits_per_sample,
            signed: flag(format.is_signed, "is_signed")?,
            byte_order: (bytes > 1).then_some(SampleEndian::Little),
        })
    });
    listed(formats, "sample formats")
}

struct PaletteInput<'call> {
    columns: Vec<SampleFormat>,
    values: &'call [i64],
    channels: Vec<FileChannelSource>,
}

/// A caller's description of a file.
pub(crate) struct FileInput<'call> {
    raw: EmuellaJ2kFileOptionsV0,
    icc_profile: &'call [u8],
    header: Option<(u32, u32, Vec<SampleFormat>)>,
    palette: Option<PaletteInput<'call>>,
    channels: Vec<FileChannelDefinition>,
    metadata: Vec<FileMetadata<'call>>,
}

impl FileInput<'_> {
    /// Call `operation` with the facade's description of the file.
    pub(crate) fn with<R>(
        &self,
        operation: impl FnOnce(&FileWriteOptions<'_>) -> Result<R, AbiFailure>,
    ) -> Result<R, AbiFailure> {
        let raw = &self.raw;
        let format = match raw.format {
            EMUELLA_J2K_FORMAT_JP2 => FileFormat::Jp2,
            EMUELLA_J2K_FORMAT_JPH => FileFormat::Jph,
            _ => return Err(unknown("format")),
        };
        let profile = self.icc_profile;
        let color = match raw.color {
            EMUELLA_J2K_FILE_COLOR_GRAYSCALE => FileColor::Grayscale,
            EMUELLA_J2K_FILE_COLOR_SRGB => FileColor::Srgb,
            EMUELLA_J2K_FILE_COLOR_SYCC => FileColor::Sycc,
            EMUELLA_J2K_FILE_COLOR_RESTRICTED_ICC => FileColor::RestrictedIccProfile(profile),
            EMUELLA_J2K_FILE_COLOR_ANY_ICC => FileColor::AnyIccProfile(profile),
            EMUELLA_J2K_FILE_COLOR_UNSPECIFIED => FileColor::Unspecified,
            EMUELLA_J2K_FILE_COLOR_PARAMETERIZED => FileColor::CodePoints(ColorCodePoints::new(
                raw.primaries,
                raw.transfer,
                raw.matrix,
                flag(raw.full_range, "full_range")?,
            )),
            _ => return Err(unknown("color")),
        };
        let has_profile = matches!(
            color,
            FileColor::RestrictedIccProfile(_) | FileColor::AnyIccProfile(_)
        );
        require(has_profile || profile.is_empty(), || {
            "icc_profile is only for a colour that has one".into()
        })?;
        let points = (raw.primaries, raw.transfer, raw.matrix, raw.full_range);
        let has_points = matches!(color, FileColor::CodePoints(_));
        require(has_points || points == (0, 0, 0, 0), || {
            "code points are only for a colour that has them".into()
        })?;
        let mut options = FileWriteOptions::new(format, color)
            .with_channels(&self.channels)
            .with_metadata(&self.metadata);
        if let Some((width, height, components)) = &self.header {
            options = options.with_header(FileImageHeader::new(*width, *height, components));
        }
        if let Some(palette) = &self.palette {
            options = options.with_palette(FilePalette::new(
                &palette.columns,
                palette.values,
                &palette.channels,
            ));
        }
        let capture = resolution(raw.has_capture_resolution, &raw.capture)?;
        let display = resolution(raw.has_display_resolution, &raw.display)?;
        if capture.is_some() || display.is_some() {
            options = options.with_resolution(ResolutionInfo::new(capture, display));
        }
        operation(&options)
    }
}

pub(crate) fn resolution(
    given: u8,
    raw: &EmuellaJ2kGridResolutionV0,
) -> Result<Option<GridResolution>, AbiFailure> {
    require(raw.reserved_bytes == [0; 6], || {
        "resolution reserved fields must be zero".into()
    })?;
    let vertical = (
        raw.vertical_numerator,
        raw.vertical_denominator,
        raw.vertical_exponent,
    );
    let horizontal = (
        raw.horizontal_numerator,
        raw.horizontal_denominator,
        raw.horizontal_exponent,
    );
    if flag(given, "has_capture_resolution and has_display_resolution")? {
        return Ok(Some(GridResolution::new(vertical, horizontal)));
    }
    require(vertical == (0, 0, 0) && horizontal == (0, 0, 0), || {
        "a resolution that is not written must be zero".into()
    })?;
    Ok(None)
}

fn channel_source(raw: &EmuellaJ2kFileChannelSourceV0) -> Result<FileChannelSource, AbiFailure> {
    require(raw.reserved_byte == 0, || {
        "channel source reserved field must be zero".into()
    })?;
    match raw.kind {
        EMUELLA_J2K_CHANNEL_SOURCE_COMPONENT => {
            require(raw.column == 0, || {
                "a channel that is a component as it is has no column".into()
            })?;
            Ok(FileChannelSource::Component(raw.component))
        }
        EMUELLA_J2K_CHANNEL_SOURCE_PALETTE => Ok(FileChannelSource::Palette {
            component: raw.component,
            column: u8::try_from(raw.column)
                .map_err(|_| AbiFailure::invalid("a palette column exceeds 255"))?,
        }),
        _ => Err(unknown("channel source kind")),
    }
}

fn channel_definition(
    raw: &EmuellaJ2kFileChannelDefinitionV0,
) -> Result<FileChannelDefinition, AbiFailure> {
    let kind = match raw.kind {
        EMUELLA_J2K_CHANNEL_KIND_COLOR => FileChannelKind::Color,
        EMUELLA_J2K_CHANNEL_KIND_OPACITY => FileChannelKind::Opacity,
        EMUELLA_J2K_CHANNEL_KIND_PREMULTIPLIED_OPACITY => FileChannelKind::PremultipliedOpacity,
        EMUELLA_J2K_CHANNEL_KIND_APPLICATION_DEFINED => FileChannelKind::ApplicationDefined,
        EMUELLA_J2K_CHANNEL_KIND_UNSPECIFIED => FileChannelKind::Unspecified,
        _ => return Err(unknown("channel kind")),
    };
    let association = match raw.association {
        EMUELLA_J2K_CHANNEL_ASSOCIATION_IMAGE => FileChannelAssociation::Image,
        EMUELLA_J2K_CHANNEL_ASSOCIATION_NONE => FileChannelAssociation::None,
        color => FileChannelAssociation::Color(color),
    };
    Ok(FileChannelDefinition::new(raw.channel, kind, association))
}

/// # Safety
/// The caller supplies the bytes and identifiers that `raw` counts.
unsafe fn read_metadata<'call>(
    call: &'call ForeignCall,
    raw: &EmuellaJ2kFileMetadataV0,
) -> Result<FileMetadata<'call>, AbiFailure> {
    require(raw.reserved_bytes == [0; 3], || {
        "metadata reserved fields must be zero".into()
    })?;
    // SAFETY: The caller supplies the initialised bytes that the box counts.
    let data = unsafe { call.slice(raw.data, raw.data_bytes, "metadata data") }?;
    let id_bytes = usize::try_from(u64::from(raw.id_count) * 16)
        .map_err(|_| AbiFailure::invalid("metadata ids exceed the address space"))?;
    // SAFETY: The caller supplies 16 initialised bytes for each identifier that the box counts.
    let ids = unsafe { call.slice(raw.ids, id_bytes, "metadata ids") }?;
    let (ids, _) = ids.as_chunks::<16>();
    let id_count = match raw.kind {
        EMUELLA_J2K_METADATA_UUID => 1,
        EMUELLA_J2K_METADATA_UUID_INFO => ids.len(),
        _ => 0,
    };
    require(ids.len() == id_count, || {
        format!("a metadata box of this kind has {id_count} ids")
    })?;
    Ok(match raw.kind {
        EMUELLA_J2K_METADATA_XML => FileMetadata::Xml(data),
        EMUELLA_J2K_METADATA_UUID => FileMetadata::Uuid { id: ids[0], data },
        EMUELLA_J2K_METADATA_UUID_INFO => FileMetadata::UuidInfo {
            ids,
            url: std::str::from_utf8(data)
                .map_err(|_| AbiFailure::invalid("a UUID Info URL must be UTF-8"))?,
        },
        EMUELLA_J2K_METADATA_INTELLECTUAL_PROPERTY => FileMetadata::IntellectualProperty(data),
        _ => return Err(unknown("metadata kind")),
    })
}

/// # Safety
/// As [`versioned`] for a non-null pointer, and for the structures and arrays
/// it names and those that their values name.
pub(crate) unsafe fn read_file<'call>(
    call: &'call ForeignCall,
    pointer: *const EmuellaJ2kFileOptionsV0,
) -> Result<Option<FileInput<'call>>, AbiFailure> {
    // SAFETY: The caller supplies the file structure of a non-null pointer.
    let Some(raw) = unsafe { optional(pointer) }? else {
        return Ok(None);
    };
    // SAFETY: The caller supplies the initialised bytes of the profile.
    let icc_profile = unsafe { call.slice(raw.icc_profile, raw.icc_profile_bytes, "icc_profile") }?;
    // SAFETY: The caller supplies the header structure of a non-null pointer.
    let header = match unsafe { optional(raw.header) }? {
        None => None,
        Some(header) => {
            // SAFETY: The caller supplies the component formats that the header counts.
            let components = unsafe {
                call.bounded(
                    header.components,
                    header.component_count,
                    EMUELLA_J2K_ENCODE_MAX_COMPONENTS,
                    "header components",
                )
            }?;
            Some((header.width, header.height, sample_formats(components)?))
        }
    };
    // SAFETY: The caller supplies the palette structure of a non-null pointer.
    let palette = match unsafe { optional(raw.palette) }? {
        None => None,
        Some(palette) => {
            // SAFETY: The caller supplies the column formats that the palette counts.
            let columns = unsafe {
                call.bounded(
                    palette.columns,
                    palette.column_count,
                    255,
                    "palette columns",
                )
            }?;
            // SAFETY: The caller supplies the values that the palette counts.
            let values = unsafe {
                call.bounded(
                    palette.values,
                    palette.value_count,
                    255 * 1024,
                    "palette values",
                )
            }?;
            // SAFETY: The caller supplies the channel sources that the palette counts.
            let channels = unsafe {
                call.bounded(
                    palette.channels,
                    palette.channel_count,
                    65_536,
                    "palette channels",
                )
            }?;
            Some(PaletteInput {
                columns: sample_formats(columns)?,
                values,
                channels: listed(channels.iter().map(channel_source), "palette channels")?,
            })
        }
    };
    // SAFETY: The caller supplies the channel definitions that the file counts.
    let channels = unsafe { call.bounded(raw.channels, raw.channel_count, 65_535, "channels") }?;
    // SAFETY: The caller supplies the metadata boxes that the file counts.
    let boxes = unsafe { call.bounded(raw.metadata, raw.metadata_count, 65_536, "metadata") }?;
    let mut metadata = list_of(boxes.len(), "metadata")?;
    for raw in boxes {
        // SAFETY: The caller supplies the bytes and identifiers that each box counts.
        metadata.push(unsafe { read_metadata(call, raw) }?);
    }
    Ok(Some(FileInput {
        raw,
        icc_profile,
        header,
        palette,
        channels: listed(channels.iter().map(channel_definition), "channels")?,
        metadata,
    }))
}

/// Pass `bytes`, which belong at `offset`, to the writer in order, in pieces of
/// its size at most.
///
/// # Safety
/// The caller supplies a callback that keeps the documented contract and a
/// context that is valid for it.
pub(crate) unsafe fn write_pieces(
    writer: &EmuellaJ2kWriterV0,
    mut offset: u64,
    bytes: &[u8],
) -> Result<(), AbiFailure> {
    let write = writer
        .write
        .ok_or_else(|| AbiFailure::invalid("writer callback must be non-null"))?;
    let piece_bytes = match writer.max_piece_bytes {
        0 => EMUELLA_J2K_ENCODED_DEFAULT_PIECE_BYTES,
        bytes => bytes,
    };
    for piece in bytes.chunks(piece_bytes) {
        // SAFETY: the callback is non-null and, by the caller contract, does
        // not unwind, retain the pointer or read beyond `length`. `piece` is
        // initialised immutable Rust storage that this call keeps alive, no
        // lock is held, and the callback runs on the calling thread.
        let status = unsafe { write(writer.context, offset, piece.as_ptr(), piece.len()) };
        if status != EMUELLA_J2K_STATUS_OK {
            return Err(AbiFailure {
                status: EMUELLA_J2K_STATUS_WRITER_IO,
                feature: EMUELLA_J2K_FEATURE_NONE,
                message: format!("writer callback returned status {status} at offset {offset}"),
            });
        }
        offset += piece.len() as u64;
    }
    Ok(())
}

#[unsafe(no_mangle)]
/// Tell what an image needs to be encoded, making every check of
/// `emuella_j2k_encode` that comes before the samples.
///
/// `samples` and `sample_bytes` of each component are not read; the other
/// fields are. `options` and `markers` may be null for the defaults.
///
/// # Safety
/// The obligations of `emuella_j2k_encode` for `image`, `options`, `markers`
/// and `error_output` apply, but for the samples. `output` must provide
/// writable storage for one structure, disjoint from every input.
pub unsafe extern "C" fn emuella_j2k_encode_requirements(
    image: *const EmuellaJ2kEncodeImageV0,
    options: *const EmuellaJ2kEncodeOptionsV0,
    markers: *const EmuellaJ2kEncodeMarkersV0,
    output: *mut EmuellaJ2kEncodeRequirementsV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        let call = ForeignCall;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe {
            checked_write(
                output,
                EmuellaJ2kEncodeRequirementsV0::default(),
                "requirements_output",
            )
        }?;
        // SAFETY: The export supplies the image and what it names, but for the samples.
        let image = unsafe { read_image(&call, image, false) }?;
        // SAFETY: The export supplies the options and what they name.
        let options = unsafe { read_options(&call, options) }?;
        // SAFETY: The export supplies the markers and what they name.
        let markers = unsafe { read_markers(&call, markers) }?;
        let needs = image.with(|image| {
            MarkersInput::with(markers.as_ref(), |markers| {
                general_encode_requirements(image, &options, markers).map_err(AbiFailure::from)
            })
        })?;
        let needs = EmuellaJ2kEncodeRequirementsV0 {
            struct_size: size_of::<EmuellaJ2kEncodeRequirementsV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            component_samples: needs.component_samples,
            code_blocks: needs.code_blocks,
            working_bytes: needs.working_bytes,
        };
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, needs, "requirements_output") }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Give the step of `EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED` that is nearest to
/// `size`, in sample values, for a component of `bits_per_sample` and
/// `decomposition_levels`.
///
/// `size` is that of the finest level before the gain of its sub-bands, which
/// multiplies it by 2 or 4, and each coarser level has half the size of the one
/// before. An error of that size then counts for about as much in the image from
/// any sub-band. Without decomposition, `size` is that of LL. The step that is
/// written, and that `output` receives, is that of LL: 0.5 for 8 bits and 5 levels
/// is exponent 13 and mantissa 0. `bits_per_sample` is the precision of the
/// component, or what a point transform makes of it, or with component stages what
/// `emuella_j2k_encode_component_depths` gives.
///
/// A size that no exponent of 0 to 31 gives to every level, or that is not a number
/// above zero, fails with `INVALID_ARGUMENT` and leaves `output` zero.
///
/// # Safety
/// `output` must provide writable storage for one step and a non-null
/// `error_output` for one error pointer, disjoint from each other.
pub unsafe extern "C" fn emuella_j2k_encode_step_derived_for_size(
    size: f64,
    bits_per_sample: u8,
    decomposition_levels: u8,
    output: *mut EmuellaJ2kEncodeStepV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, EmuellaJ2kEncodeStepV0::default(), "step_output") }?;
        let found =
            GeneralEncodeStep::derived_for_size(size, bits_per_sample, decomposition_levels)
                .map_err(|error| AbiFailure::invalid(format!("size {size}: {error}")))?;
        let step = EmuellaJ2kEncodeStepV0 {
            exponent: found.exponent(),
            reserved_byte: 0,
            mantissa: found.mantissa(),
        };
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, step, "step_output") }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Encode an image to a raw codestream, or to a JP2 or JPH file.
///
/// A null `file` gives the raw codestream. `options`, `markers` and `control`
/// may be null for the defaults. The bytes are those of the Rust facade's
/// `encode_general_with` and `encode_general_file` for the same description.
/// Read the result with `emuella_j2k_encoded_size` and
/// `emuella_j2k_encoded_copy`, or `emuella_j2k_encoded_write`. Failure clears
/// `output` to null and publishes nothing.
///
/// Set both ceilings of `control` where the image or its parameters come from
/// someone who is not trusted; `EmuellaJ2kEncodeControlV0` says why.
///
/// A description that cannot be encoded, a quality layer's target included,
/// fails with `INVALID_ARGUMENT`, a sample outside its declared precision with
/// `INVALID_INPUT`, and an exceeded limit of `control` or bound of the encoder
/// with `RESOURCE_LIMIT`. A stride, step or dimensions whose products overflow,
/// and memory that the system does not give the encoder, are also
/// `INVALID_INPUT`, with the cause in the diagnostic.
///
/// # Safety
/// Every non-null input structure must provide a readable, initialised
/// size/version prefix and as much of the initialised structure as its
/// `struct_size` states. An image's components must be
/// `component_count` such structures, each `struct_size` bytes after the one
/// before. Every pointer with a non-zero count must name that many readable,
/// initialised, consecutive values, padding in and between rows of samples
/// included. All of it must stay readable and unwritten throughout this
/// synchronous call, by any thread; nothing is retained after it. `output` must
/// provide writable storage for one handle and a non-null `error_output` for
/// one error pointer, disjoint from every input and from each other. Returned
/// handles belong to the caller and must be released exactly once with their
/// matching destroy function. Null, misaligned and overflowing arguments are
/// rejected where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_encode(
    image: *const EmuellaJ2kEncodeImageV0,
    options: *const EmuellaJ2kEncodeOptionsV0,
    markers: *const EmuellaJ2kEncodeMarkersV0,
    control: *const EmuellaJ2kEncodeControlV0,
    file: *const EmuellaJ2kFileOptionsV0,
    output: *mut *mut EmuellaJ2kEncoded,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export's obligations are those of the companion, and a null
    // cancellation handle has none.
    unsafe {
        emuella_j2k_encode_cancellable(
            image,
            options,
            markers,
            control,
            file,
            ptr::null(),
            output,
            error_output,
        )
    }
}

#[unsafe(no_mangle)]
/// Encode as `emuella_j2k_encode` does, until `cancel` is requested.
///
/// A request that is seen returns `EMUELLA_J2K_STATUS_CANCELLED` and clears
/// `output` to null. It is looked for before each code-block, each level of a
/// wavelet transform and each tile. A null `cancel` is an encode that cannot be
/// stopped.
///
/// # Safety
/// The obligations of `emuella_j2k_encode` apply. `cancel` must be null or an
/// exact live cancellation handle from this library, not destroyed during the
/// call.
#[allow(clippy::too_many_arguments, reason = "the C signature")]
pub unsafe extern "C" fn emuella_j2k_encode_cancellable(
    image: *const EmuellaJ2kEncodeImageV0,
    options: *const EmuellaJ2kEncodeOptionsV0,
    markers: *const EmuellaJ2kEncodeMarkersV0,
    control: *const EmuellaJ2kEncodeControlV0,
    file: *const EmuellaJ2kFileOptionsV0,
    cancel: *const EmuellaJ2kCancel,
    output: *mut *mut EmuellaJ2kEncoded,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        let call = ForeignCall;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "encoded_output") }?;
        // SAFETY: The export supplies the image and what it names.
        let image = unsafe { read_image(&call, image, true) }?;
        // SAFETY: The export supplies the options and what they name.
        let options = unsafe { read_options(&call, options) }?;
        // SAFETY: The export supplies the markers and what they name.
        let markers = unsafe { read_markers(&call, markers) }?;
        // SAFETY: The export supplies the control structure.
        let mut control = unsafe { read_control(control) }?;
        // SAFETY: The export keeps a non-null cancellation handle live for this call.
        if let Some(stop) = unsafe { stop_flag(cancel) }? {
            control = control.with_stop(stop);
        }
        // SAFETY: The export supplies the file description and what it names.
        let file = unsafe { read_file(&call, file) }?;
        #[cfg(test)]
        if FORCE_DECODE_PANIC.with(|force| force.replace(false)) {
            panic!("C ABI encode panic containment test");
        }
        let bytes = image.with(|image| {
            MarkersInput::with(markers.as_ref(), |markers| match &file {
                None => encode_general_with(image, &options, markers, &control)
                    .map_err(AbiFailure::from),
                Some(file) => file.with(|file| {
                    encode_general_file(image, &options, markers, &control, file)
                        .map_err(AbiFailure::from)
                }),
            })
        })?;
        let encoded = Box::new(EncodedState { bytes });
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                Box::into_raw(encoded).cast::<EmuellaJ2kEncoded>(),
                "encoded_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Write a JP2 or JPH file around a codestream, whose bytes do not change.
///
/// The bytes are those of the Rust facade's `wrap_codestream`. A codestream
/// that is damaged or truncated fails with `INVALID_INPUT`, and one that the
/// file cannot describe with the status of the reason. Failure clears `output`
/// to null and publishes nothing.
///
/// # Safety
/// `codestream` must provide `codestream_bytes` readable, initialised bytes.
/// `file` must not be null. The obligations of `emuella_j2k_encode` for `file`,
/// `output` and `error_output`, and for inputs that must stay unwritten, apply.
pub unsafe extern "C" fn emuella_j2k_wrap_codestream(
    codestream: *const u8,
    codestream_bytes: usize,
    file: *const EmuellaJ2kFileOptionsV0,
    output: *mut *mut EmuellaJ2kEncoded,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        let call = ForeignCall;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "encoded_output") }?;
        // SAFETY: The export supplies the initialised bytes of the codestream.
        let codestream = unsafe { call.slice(codestream, codestream_bytes, "codestream") }?;
        // SAFETY: The export supplies the file description and what it names.
        let file = unsafe { read_file(&call, file) }?
            .ok_or_else(|| AbiFailure::invalid("file must be non-null and aligned"))?;
        let bytes =
            file.with(|file| wrap_codestream(codestream, file).map_err(AbiFailure::from))?;
        let encoded = Box::new(EncodedState { bytes });
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                Box::into_raw(encoded).cast::<EmuellaJ2kEncoded>(),
                "encoded_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Read the exact size of an encoded codestream or file.
///
/// # Safety
/// `encoded` must be null or an exact live handle from this library, kept alive
/// for the call. `output` must provide writable storage for one value and a
/// non-null `error_output` for one error pointer, disjoint from each other.
pub unsafe extern "C" fn emuella_j2k_encoded_size(
    encoded: *const EmuellaJ2kEncoded,
    output: *mut usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        let encoded = unsafe { handle_ref::<EmuellaJ2kEncoded, EncodedState>(encoded, "encoded") }?;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, encoded.bytes.len(), "size_output") }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Copy an encoded codestream or file to caller-owned memory.
///
/// A `capacity` below the size that `emuella_j2k_encoded_size` gives fails with
/// `INVALID_ARGUMENT` before a byte is written. Bytes beyond the size are left
/// as they are.
///
/// # Safety
/// `encoded` must be null or an exact live handle from this library, kept alive
/// for the call. `destination` must provide `capacity` writable bytes,
/// exclusively accessible during the call and disjoint from the handle. A
/// non-null `error_output` must provide writable, disjoint storage for one error
/// pointer.
pub unsafe extern "C" fn emuella_j2k_encoded_copy(
    encoded: *const EmuellaJ2kEncoded,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        let encoded = unsafe { handle_ref::<EmuellaJ2kEncoded, EncodedState>(encoded, "encoded") }?;
        require(capacity >= encoded.bytes.len(), || {
            format!(
                "destination has {capacity} bytes, and {} are needed",
                encoded.bytes.len()
            )
        })?;
        // SAFETY: The caller supplies exclusive writable storage for the checked capacity.
        unsafe { checked_copy(destination, &encoded.bytes) }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Pass an encoded codestream or file to a writer callback.
///
/// The callback runs on the calling thread, once for each piece of at most
/// `max_piece_bytes`, in ascending offsets without gaps. Its first non-zero
/// return ends the writing with `WRITER_IO`, and what it took is the caller's to
/// discard. The handle does not change, so the writing may start again.
///
/// # Safety
/// `encoded` must be null or an exact live handle from this library, kept alive
/// for the call. `writer` must provide a readable, initialised size/version
/// prefix and, when it advertises the full size, the complete structure, with a
/// context valid for its callback throughout the call. The callback must use
/// the platform C calling convention, return normally without unwinding, read
/// no more than `length` bytes, neither write to them nor retain the pointer,
/// and not destroy the handle. It may otherwise call this library, with the
/// same handle too. A non-null
/// `error_output` must provide writable, disjoint storage for one error pointer.
pub unsafe extern "C" fn emuella_j2k_encoded_write(
    encoded: *const EmuellaJ2kEncoded,
    writer: *const EmuellaJ2kWriterV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        let encoded = unsafe { handle_ref::<EmuellaJ2kEncoded, EncodedState>(encoded, "encoded") }?;
        // SAFETY: The export supplies the writer structure.
        let writer = unsafe { versioned(writer) }?;
        // SAFETY: The export supplies the callback contract and a valid context.
        unsafe { write_pieces(&writer, 0, &encoded.bytes) }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy an encoded codestream or file.
///
/// # Safety
/// `encoded` must be null or the exact live handle returned by this library. A
/// non-null handle transfers ownership back exactly once, after every call
/// using it has returned, and must not be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_encoded_destroy(encoded: *mut EmuellaJ2kEncoded) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kEncoded, EncodedState>(encoded) }
    }));
}

#[cfg(test)]
pub(crate) mod tests;
