//! JPX files: one that is open, and its description, which the caller copies
//! from the lists that it has. The contract is `docs/c-abi-safety-contract.md`,
//! under "JPX files".

use super::*;
use emuella_j2k::{
    JpxChannelDefinition, JpxChannelFormat, JpxChannelSource, JpxCodestream, JpxColorMethod,
    JpxColorSpecification, JpxDeparture, JpxEntity, JpxFile, JpxFragment, JpxGridResolution,
    JpxInstruction, JpxInstructionSet, JpxLayerExtension, JpxLimits, JpxMetadata, JpxMetadataBox,
    JpxMetadataPlace, JpxOpacity, JpxPixelFormat, JpxRegisteredCodestream, JpxRule,
    JpxSampleFormat, read_jpx,
};
use std::sync::Arc;

/// Whatever a later release adds to a list of values for JPX files, where this
/// ABI has no value for it yet.
pub const EMUELLA_J2K_JPX_OTHER: u8 = 255;

/// The minor version of a file of the `jpx ` brand is not 1 (clause M.8).
pub const EMUELLA_J2K_JPX_RULE_MINOR_VERSION: u8 = 1;
/// The Reader Requirements box does not follow the File Type box immediately
/// (clause M.11.1).
pub const EMUELLA_J2K_JPX_RULE_REQUIREMENTS_AFTER_FILE_TYPE: u8 = 2;
/// The Reader Requirements box does not list how codestreams are fragmented
/// (clause M.11.1).
pub const EMUELLA_J2K_JPX_RULE_FRAGMENTS_LISTED: u8 = 3;
/// The fragments of the first codestream are out of order in a JPX baseline
/// file (clause M.9.2.5).
pub const EMUELLA_J2K_JPX_RULE_BASELINE_FRAGMENT_ORDER: u8 = 4;
/// The JP2 Header box is too late in a JPX baseline file (clause M.9.2.7).
pub const EMUELLA_J2K_JPX_RULE_BASELINE_HEADER_POSITION: u8 = 5;
/// A Cross-Reference box is in a Colour Group or Composition box (clause
/// M.11.4).
pub const EMUELLA_J2K_JPX_RULE_CROSS_REFERENCE_PLACE: u8 = 6;
/// Metadata is before or among the groups of a Compositing Layer Extensions box
/// (clause M.11.21).
pub const EMUELLA_J2K_JPX_RULE_EXTENSION_METADATA_PLACE: u8 = 7;

/// A codestream in one box of the file.
pub const EMUELLA_J2K_JPX_CODESTREAM_CONTIGUOUS: u8 = 0;
/// A codestream in fragments.
pub const EMUELLA_J2K_JPX_CODESTREAM_FRAGMENTED: u8 = 1;

/// A colour specification by the number of a colourspace. Its data are the
/// parameters of the colourspace, if any.
pub const EMUELLA_J2K_JPX_COLOR_ENUMERATED: u8 = 0;
/// A colour specification by an ICC profile of the kind that Part 1 defines,
/// which is its data.
pub const EMUELLA_J2K_JPX_COLOR_RESTRICTED_ICC: u8 = 1;
/// A colour specification by any ICC profile, which is its data.
pub const EMUELLA_J2K_JPX_COLOR_ANY_ICC: u8 = 2;
/// A colour specification by the method of a vendor, whose parameters are its
/// data.
pub const EMUELLA_J2K_JPX_COLOR_VENDOR: u8 = 3;
/// A colour specification by code points of Rec. ITU-T H.273.
pub const EMUELLA_J2K_JPX_COLOR_PARAMETERIZED: u8 = 4;

/// A layer without an Opacity box.
pub const EMUELLA_J2K_JPX_OPACITY_NONE: u8 = 0;
/// The last channel of a layer is opacity.
pub const EMUELLA_J2K_JPX_OPACITY_LAST_CHANNEL: u8 = 1;
/// The last channel of a layer is opacity, and its colours are premultiplied.
pub const EMUELLA_J2K_JPX_OPACITY_PREMULTIPLIED_LAST_CHANNEL: u8 = 2;
/// Samples of one colour of a layer are transparent.
pub const EMUELLA_J2K_JPX_OPACITY_CHROMA_KEY: u8 = 3;

/// A channel of integers.
pub const EMUELLA_J2K_JPX_PIXEL_INTEGER: u8 = 0;
/// A channel of the mantissas of numbers whose exponents are another channel.
pub const EMUELLA_J2K_JPX_PIXEL_MANTISSA: u8 = 1;
/// A channel of exponents.
pub const EMUELLA_J2K_JPX_PIXEL_EXPONENT: u8 = 2;
/// A channel of fixed-point numbers.
pub const EMUELLA_J2K_JPX_PIXEL_FIXED_POINT: u8 = 3;
/// A channel of floating-point numbers.
pub const EMUELLA_J2K_JPX_PIXEL_FLOATING_POINT: u8 = 4;

/// An Association box: the boxes that have it as their parent are associated
/// with the first of them.
pub const EMUELLA_J2K_JPX_METADATA_ASSOCIATION: u8 = 0;
/// A Grouping box: the boxes that have it as their parent are as if they were
/// beside it.
pub const EMUELLA_J2K_JPX_METADATA_GROUP: u8 = 1;
/// A Number List box, whose entities `emuella_j2k_jpx_file_entities` gives.
pub const EMUELLA_J2K_JPX_METADATA_NUMBER_LIST: u8 = 2;
/// A Label box, whose data are its text in UTF-8.
pub const EMUELLA_J2K_JPX_METADATA_LABEL: u8 = 3;
/// A box that begins with a UUID. Its data are what follows that.
pub const EMUELLA_J2K_JPX_METADATA_IDENTIFIED: u8 = 4;
/// Any other metadata box, whose data are its contents.
pub const EMUELLA_J2K_JPX_METADATA_CONTENTS: u8 = 5;

/// At the top level of the file.
pub const EMUELLA_J2K_JPX_PLACE_FILE: u8 = 0;
/// In the JP2 Header box.
pub const EMUELLA_J2K_JPX_PLACE_JP2_HEADER: u8 = 1;
/// In the Codestream Header box of the number that `place_index` has.
pub const EMUELLA_J2K_JPX_PLACE_CODESTREAM_HEADER: u8 = 2;
/// In the Compositing Layer Header box of the number that `place_index` has.
pub const EMUELLA_J2K_JPX_PLACE_LAYER_HEADER: u8 = 3;
/// In the Fragment Table box of the codestream that `place_index` has.
pub const EMUELLA_J2K_JPX_PLACE_FRAGMENT_TABLE: u8 = 4;
/// In a Multiple Codestream box.
pub const EMUELLA_J2K_JPX_PLACE_MULTIPLE_CODESTREAMS: u8 = 5;
/// In the layer extension that `place_index` has, and in no header there.
pub const EMUELLA_J2K_JPX_PLACE_LAYER_EXTENSION: u8 = 6;
/// In Codestream Header box `place_header` of layer extension `place_index`.
pub const EMUELLA_J2K_JPX_PLACE_EXTENSION_CODESTREAM_HEADER: u8 = 7;
/// In Compositing Layer Header box `place_header` of layer extension
/// `place_index`.
pub const EMUELLA_J2K_JPX_PLACE_EXTENSION_LAYER_HEADER: u8 = 8;

/// All that the file shows.
pub const EMUELLA_J2K_JPX_ENTITY_RENDERED_RESULT: u8 = 0;
/// The codestream of the number.
pub const EMUELLA_J2K_JPX_ENTITY_CODESTREAM: u8 = 1;
/// The compositing layer of the number.
pub const EMUELLA_J2K_JPX_ENTITY_LAYER: u8 = 2;

/// A JPX file that is open, immutable and owned by the library.
pub enum EmuellaJ2kJpxFile {}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Limits on the reading of a JPX file. A null pointer to this structure is as
/// one with every field after `reserved` zero.
pub struct EmuellaJ2kJpxFileOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Most bytes in the file, or zero for 256 MiB.
    pub max_file_bytes: u64,
    /// Most bytes that are copied or joined from its boxes at a time, or zero
    /// for 256 MiB.
    pub max_bytes: u64,
    /// Most boxes that are read, or zero for 65536.
    pub max_boxes: u32,
    pub reserved_word: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What a JPX file has. Each count is of a list that a function of its own
/// describes.
pub struct EmuellaJ2kJpxFileInfoV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The Fully Understand Aspects mask of the Reader Requirements box.
    pub fully_understand: u64,
    /// Its Decode Completely mask.
    pub display: u64,
    /// The rules of the standard that the file breaks: 0 for one without fault.
    /// See `emuella_j2k_jpx_file_departure`.
    pub departure_count: usize,
    pub compatible_brand_count: usize,
    pub requirement_count: usize,
    pub codestream_count: usize,
    /// How many of the codestreams, the first ones, are at the top level of the
    /// file.
    pub top_level_codestream_count: usize,
    /// All compositing layers.
    pub layer_count: usize,
    /// How many of the layers, the first ones, no layer extension defines. The
    /// composition is of these.
    pub base_layer_count: usize,
    /// The presentation threads beside the composition alone, which is thread
    /// 0.
    pub presentation_thread_count: usize,
    /// The layer extensions.
    pub extension_count: usize,
    /// All instruction sets: those of the composition, then those of each group
    /// of each layer extension.
    pub instruction_set_count: usize,
    /// How many of the instruction sets, the first ones, are the composition's.
    pub composition_instruction_set_count: usize,
    pub data_reference_count: usize,
    pub metadata_count: usize,
    /// The minor version of the File Type box.
    pub minor_version: u32,
    /// The size of the pictures of the composition. Zero, as the other fields
    /// of the composition, in a file without one.
    pub composition_width: u32,
    pub composition_height: u32,
    /// The brand of the File Type box.
    pub brand: [u8; 4],
    /// One when the file has a composition.
    pub has_composition: u8,
    /// How many times the composition is repeated once it has been shown.
    pub composition_repeats: u8,
    /// One when it is repeated without end, and `composition_repeats` is zero.
    pub composition_repeats_forever: u8,
    pub reserved_bytes: [u8; 5],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A rule of ISO/IEC 15444-2 that a JPX file breaks.
pub struct EmuellaJ2kJpxDepartureV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Bytes that `emuella_j2k_jpx_file_copy_departure_message` gives.
    pub message_bytes: usize,
    /// The position in the file of the first box that breaks the rule.
    pub offset: u64,
    /// The position of the first box that breaks it in a way that leaves a
    /// picture in doubt, when `has_doubt` is one.
    pub doubt: u64,
    /// An `EMUELLA_J2K_JPX_RULE_*` value, or `EMUELLA_J2K_JPX_OTHER`.
    pub rule: u8,
    /// One when a picture is in doubt. The file then gives no codestream, layer
    /// or picture.
    pub has_doubt: u8,
    pub reserved_bytes: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A feature that the Reader Requirements box lists.
pub struct EmuellaJ2kJpxRequirementV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub mask: u64,
    /// The UUID of a feature of a vendor.
    pub vendor_id: [u8; 16],
    /// The number of a standard feature.
    pub feature: u16,
    /// One for a feature of a vendor, and zero for a standard one.
    pub is_vendor: u8,
    pub reserved_bytes: [u8; 5],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A URL of the Data Reference box.
pub struct EmuellaJ2kJpxDataReferenceV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Bytes that `emuella_j2k_jpx_file_copy_data_reference` gives.
    pub data_bytes: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A Compositing Layer Extensions box: codestreams and layers that repeat, and
/// what presentation threads do with them.
pub struct EmuellaJ2kJpxExtensionV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The number of the first codestream that has a header here.
    pub first_codestream: usize,
    /// The number of the first layer that has a header here.
    pub first_layer: usize,
    /// Codestreams in each repetition.
    pub codestream_header_count: usize,
    /// Layers in each repetition.
    pub layer_header_count: usize,
    /// The groups that `emuella_j2k_jpx_file_group` describes.
    pub group_count: usize,
    /// How many of the groups, the first ones, have instructions. Each makes a
    /// presentation thread.
    pub thread_count: usize,
    pub repetitions: u32,
    /// The pictures that each thread adds, when `has_frames` is one.
    pub frames: u32,
    /// When the first picture of each thread is to be shown, in milliseconds
    /// from the first of the composition, when `has_start` is one.
    pub start: u32,
    pub has_frames: u8,
    pub has_start: u8,
    pub reserved_bytes: [u8; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A compositing group of a layer extension.
pub struct EmuellaJ2kJpxGroupV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The first layer header of the group, counted from the first of the
    /// extension.
    pub first_layer_header: usize,
    pub layer_header_count: usize,
    /// The first instruction set of the group, as
    /// `emuella_j2k_jpx_file_instruction_set` numbers them.
    pub first_instruction_set: usize,
    pub instruction_set_count: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// An Instruction Set box.
pub struct EmuellaJ2kJpxInstructionSetV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Its instructions, without repetitions.
    pub instruction_count: usize,
    /// Bytes that `emuella_j2k_jpx_file_copy_reserved_message` gives. They say
    /// what the set has that the standard reserves, so that no picture is made
    /// of it. Zero for a set without such a thing.
    pub reserved_message_bytes: usize,
    /// The milliseconds that the `life` of an instruction counts.
    pub tick: u32,
    /// How many times the set is repeated once it has been executed.
    pub repeats: u16,
    /// One when it is repeated without end, and `repeats` is zero.
    pub repeats_forever: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What an instruction does with one compositing layer: it is cropped, turned,
/// scaled and drawn.
pub struct EmuellaJ2kJpxInstructionV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Where the top left corner goes in the picture.
    pub x: u32,
    pub y: u32,
    /// The size that the layer is scaled to, when `has_size` is one.
    pub width: u32,
    pub height: u32,
    /// The part of the layer to use, in its samples, when `has_crop` is one.
    pub crop_x: u32,
    pub crop_y: u32,
    pub crop_width: u32,
    pub crop_height: u32,
    /// The ticks until the next instruction: 0 to execute both together.
    pub life: u32,
    /// The instruction that has the same layer again, counted from this one, or
    /// 0 when none has.
    pub next_use: u32,
    pub has_size: u8,
    pub has_crop: u8,
    /// One when the layer stays in the picture for the instructions after this
    /// one.
    pub persists: u8,
    /// One to wait for the user before the next instruction. `life` is zero
    /// then.
    pub waits: u8,
    /// Quarters of a turn clockwise, 0 to 3.
    pub quarter_turns: u8,
    /// One when left and right are exchanged after that.
    pub flipped: u8,
    /// One when the instruction has a rotation that the standard reserves. The
    /// fields before this one are zero then.
    pub is_reserved: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Where a codestream is, and the headers that apply to it.
pub struct EmuellaJ2kJpxCodestreamV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The position in the file and the length of one in a box of its own.
    pub offset: u64,
    pub length: u64,
    /// The fragments of a fragmented one.
    pub fragment_count: usize,
    /// Bytes that `emuella_j2k_jpx_file_copy_palette` gives.
    pub palette_bytes: usize,
    /// Channels that `emuella_j2k_jpx_file_component_mapping` gives.
    pub component_mapping_count: usize,
    /// The fields of the Image Header box, when `has_image_header` is one.
    pub width: u32,
    pub height: u32,
    pub component_count: u16,
    /// Entries in each column of the palette.
    pub palette_entry_count: u16,
    pub palette_column_count: u16,
    /// An `EMUELLA_J2K_JPX_CODESTREAM_*` value, or `EMUELLA_J2K_JPX_OTHER`.
    pub kind: u8,
    pub has_image_header: u8,
    /// The format of every component, or zero bits when it is not one for all.
    /// `emuella_j2k_jpx_file_component_format` gives that of each.
    pub sample_format: EmuellaJ2kSampleFormatV0,
    /// 7 for JPEG 2000.
    pub compression_type: u8,
    pub unknown_color_space: u8,
    pub intellectual_property: u8,
    pub has_palette: u8,
    /// Without a component mapping, each component is a channel.
    pub has_component_mapping: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A fragment of a codestream.
pub struct EmuellaJ2kJpxFragmentV0 {
    /// The position of its first byte in the file that has it.
    pub offset: u64,
    pub length: u32,
    /// 0 for a fragment in the JPX file itself. Otherwise the number of a data
    /// reference, from 1.
    pub data_reference: u16,
    pub reserved_half: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What applies to a compositing layer.
pub struct EmuellaJ2kJpxLayerV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The codestreams of the layer. None when the boxes contradict one another
    /// on it: decoding it then gives the reason.
    pub codestream_count: usize,
    pub color_count: usize,
    pub channel_definition_count: usize,
    pub registration_count: usize,
    pub pixel_format_count: usize,
    /// Bytes that `emuella_j2k_jpx_file_copy_chroma_key` gives.
    pub chroma_key_bytes: usize,
    /// When `has_capture_resolution` is one.
    pub capture_resolution: EmuellaJ2kGridResolutionV0,
    /// When `has_default_display_resolution` is one.
    pub default_display_resolution: EmuellaJ2kGridResolutionV0,
    /// Fractional points in one step of the layer's grid, when
    /// `has_registration` is one.
    pub grid_x: u16,
    pub grid_y: u16,
    /// An `EMUELLA_J2K_JPX_OPACITY_*` value, or `EMUELLA_J2K_JPX_OTHER`.
    pub opacity: u8,
    /// The channels of the colour that is transparent, for a chroma key.
    pub chroma_key_channels: u8,
    /// Without channel definitions and opacity, the channels are the colours.
    pub has_channel_definitions: u8,
    pub has_registration: u8,
    pub has_pixel_formats: u8,
    pub has_capture_resolution: u8,
    pub has_default_display_resolution: u8,
    pub reserved_bytes: [u8; 5],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A colour specification of a layer.
pub struct EmuellaJ2kJpxColorV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Bytes that `emuella_j2k_jpx_file_copy_color` gives.
    pub data_bytes: usize,
    /// The UUID of the method of a vendor.
    pub vendor_id: [u8; 16],
    /// The number of an enumerated colourspace.
    pub space: u32,
    /// The code points of a parameterised one.
    pub primaries: u16,
    pub transfer: u16,
    pub matrix: u16,
    /// An `EMUELLA_J2K_JPX_COLOR_*` value, or `EMUELLA_J2K_JPX_OTHER`.
    pub method: u8,
    /// The specification of the highest precedence is to be preferred.
    pub precedence: i8,
    /// From 1, exact, to 4, poor, or 0 when it is unstated.
    pub approximation: u8,
    /// One for a parameterised colourspace with the full range of samples.
    pub full_range: u8,
    pub reserved_bytes: [u8; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// How a codestream lies on the grid of its layer, as the file has it.
pub struct EmuellaJ2kJpxRegistrationV0 {
    pub codestream: u16,
    /// Fractional points in one step of the codestream's reference grid.
    pub resolution_x: u8,
    pub resolution_y: u8,
    /// Fractional points to its first grid point.
    pub offset_x: u8,
    pub offset_y: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What the samples of a channel are.
pub struct EmuellaJ2kJpxPixelFormatV0 {
    pub channel: u16,
    /// The bits after the binary point of a fixed-point number, or those of the
    /// mantissa of a floating-point one.
    pub bits: u16,
    /// An `EMUELLA_J2K_JPX_PIXEL_*` value, or `EMUELLA_J2K_JPX_OTHER`.
    pub format: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A metadata box.
pub struct EmuellaJ2kJpxMetadataV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Bytes that `emuella_j2k_jpx_file_copy_metadata` gives.
    pub data_bytes: usize,
    /// Entities that `emuella_j2k_jpx_file_entities` gives.
    pub entity_count: usize,
    /// The number of the metadata box that this one is in, when `has_parent` is
    /// one. It is less than that of this box.
    pub parent: usize,
    pub place_index: usize,
    pub place_header: usize,
    /// The UUID of an identified box.
    pub id: [u8; 16],
    pub box_type: [u8; 4],
    /// An `EMUELLA_J2K_JPX_METADATA_*` value, or `EMUELLA_J2K_JPX_OTHER`, which
    /// says what the data are.
    pub contents: u8,
    /// An `EMUELLA_J2K_JPX_PLACE_*` value, or `EMUELLA_J2K_JPX_OTHER`.
    pub place: u8,
    pub has_parent: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What a number of a Number List box stands for.
pub struct EmuellaJ2kJpxEntityV0 {
    /// The number of a codestream or a layer.
    pub number: u32,
    /// An `EMUELLA_J2K_JPX_ENTITY_*` value, or `EMUELLA_J2K_JPX_OTHER`.
    pub kind: u8,
    pub reserved_bytes: [u8; 3],
}

input_structure!(EmuellaJ2kJpxFileOptionsV0, "jpx_file_options", |value| {
    value.reserved_word == 0
});

/// The value of an output structure with its size and version, and the fields
/// that are given.
macro_rules! output_structure {
    ($type:ident { $($field:ident $(: $value:expr)?),* $(,)? }) => {
        $type {
            struct_size: size_of::<$type>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            $($field $(: $value)?,)*
            ..Default::default()
        }
    };
}

pub(crate) use output_structure;

/// The bytes of a file, and the limits that its boxes are read with.
///
/// The facade's description borrows the bytes, which a handle that owns them
/// cannot hold. Each request reads the boxes again.
pub(crate) struct JpxContents {
    bytes: Vec<u8>,
    limits: JpxLimits,
}

impl JpxContents {
    pub(crate) fn read(&self) -> Result<JpxFile<'_>, J2kError> {
        read_jpx(&self.bytes, &self.limits)
    }
}

/// Shared with the pictures that are made of the file.
pub(crate) struct JpxFileState {
    pub(crate) contents: Arc<JpxContents>,
}

/// The format of a component or a column, or zero bits where it is not stated.
fn sample_format(format: Option<JpxSampleFormat>) -> EmuellaJ2kSampleFormatV0 {
    format.map_or_else(Default::default, |format| EmuellaJ2kSampleFormatV0 {
        bits_per_sample: format.bits_per_sample,
        is_signed: format.signed.into(),
    })
}

/// The instruction sets of the file, each with its number.
fn instruction_sets<'f, 'a>(
    file: &'f JpxFile<'a>,
) -> impl Iterator<Item = &'f JpxInstructionSet<'a>> {
    let composition = file
        .composition
        .iter()
        .flat_map(|one| &one.instruction_sets);
    let groups = file.extensions.iter().flat_map(|one| &one.groups);
    composition.chain(groups.flat_map(|one| &one.instruction_sets))
}

fn file_info(file: &JpxFile<'_>) -> EmuellaJ2kJpxFileInfoV0 {
    let composition = file.composition.as_ref();
    let requirements = &file.requirements;
    output_structure!(EmuellaJ2kJpxFileInfoV0 {
        fully_understand: requirements.fully_understand,
        display: requirements.display,
        departure_count: file.departures().len(),
        compatible_brand_count: file.compatible_brands.len(),
        requirement_count: requirements.standard.len() + requirements.vendor.len(),
        codestream_count: file.codestreams.len(),
        top_level_codestream_count: file.top_level_codestreams,
        layer_count: file.layer_count(),
        base_layer_count: file.layers,
        presentation_thread_count: file.presentation_threads(),
        extension_count: file.extensions.len(),
        instruction_set_count: instruction_sets(file).count(),
        composition_instruction_set_count: composition.map_or(0, |one| one.instruction_sets.len()),
        data_reference_count: file.data_references.len(),
        metadata_count: file.metadata.len(),
        minor_version: file.minor_version,
        composition_width: composition.map_or(0, |one| one.width),
        composition_height: composition.map_or(0, |one| one.height),
        brand: file.brand,
        has_composition: composition.is_some().into(),
        composition_repeats: composition.and_then(|one| one.repeats).unwrap_or(0),
        composition_repeats_forever: composition.is_some_and(|one| one.repeats.is_none()).into(),
    })
}

/// What the file does that breaks the rule, and the clause that has the rule.
fn departure_message(one: &JpxDeparture) -> String {
    format!("{} ({})", one.rule, one.rule.clause())
}

fn departure(one: &JpxDeparture) -> EmuellaJ2kJpxDepartureV0 {
    let rule = match one.rule {
        JpxRule::MinorVersion => EMUELLA_J2K_JPX_RULE_MINOR_VERSION,
        JpxRule::RequirementsAfterFileType => EMUELLA_J2K_JPX_RULE_REQUIREMENTS_AFTER_FILE_TYPE,
        JpxRule::FragmentsListed => EMUELLA_J2K_JPX_RULE_FRAGMENTS_LISTED,
        JpxRule::BaselineFragmentOrder => EMUELLA_J2K_JPX_RULE_BASELINE_FRAGMENT_ORDER,
        JpxRule::BaselineHeaderPosition => EMUELLA_J2K_JPX_RULE_BASELINE_HEADER_POSITION,
        JpxRule::CrossReferencePlace => EMUELLA_J2K_JPX_RULE_CROSS_REFERENCE_PLACE,
        JpxRule::ExtensionMetadataPlace => EMUELLA_J2K_JPX_RULE_EXTENSION_METADATA_PLACE,
        _ => EMUELLA_J2K_JPX_OTHER,
    };
    output_structure!(EmuellaJ2kJpxDepartureV0 {
        message_bytes: departure_message(one).len(),
        offset: one.offset,
        doubt: one.doubt.unwrap_or(0),
        rule,
        has_doubt: one.doubt.is_some().into(),
    })
}

/// The standard features, and then those of vendors.
fn requirement(file: &JpxFile<'_>, index: usize) -> EmuellaJ2kJpxRequirementV0 {
    let requirements = &file.requirements;
    match requirements.standard.get(index) {
        Some(one) => output_structure!(EmuellaJ2kJpxRequirementV0 {
            mask: one.mask,
            feature: one.feature,
        }),
        None => {
            let one = &requirements.vendor[index - requirements.standard.len()];
            output_structure!(EmuellaJ2kJpxRequirementV0 {
                mask: one.mask,
                vendor_id: one.id,
                is_vendor: 1,
            })
        }
    }
}

fn layer_extension(one: &JpxLayerExtension<'_>) -> EmuellaJ2kJpxExtensionV0 {
    output_structure!(EmuellaJ2kJpxExtensionV0 {
        first_codestream: one.first_codestream,
        first_layer: one.first_layer,
        codestream_header_count: one.codestream_headers.len(),
        layer_header_count: one.layer_headers.len(),
        group_count: one.groups.len(),
        thread_count: one.threads,
        repetitions: one.repetitions,
        frames: one.frames.unwrap_or(0),
        start: one.start.unwrap_or(0),
        has_frames: one.frames.is_some().into(),
        has_start: one.start.is_some().into(),
    })
}

/// The groups of extension `index`, or a refusal.
fn groups(file: &JpxFile<'_>, index: usize) -> Result<Vec<EmuellaJ2kJpxGroupV0>, AbiFailure> {
    let extension = file
        .extensions
        .get(index)
        .ok_or_else(|| AbiFailure::invalid("the file has no layer extension of this number"))?;
    let composition = file
        .composition
        .iter()
        .map(|one| one.instruction_sets.len());
    let before = file.extensions[..index].iter().flat_map(|one| &one.groups);
    let before = before.map(|one| one.instruction_sets.len());
    let mut first = composition.chain(before).sum();
    let groups = extension.groups.iter().map(|one| {
        let group = output_structure!(EmuellaJ2kJpxGroupV0 {
            first_layer_header: one.layer_headers.start,
            layer_header_count: one.layer_headers.len(),
            first_instruction_set: first,
            instruction_set_count: one.instruction_sets.len(),
        });
        first += group.instruction_set_count;
        group
    });
    Ok(groups.collect())
}

fn instruction_set(one: &JpxInstructionSet<'_>) -> EmuellaJ2kJpxInstructionSetV0 {
    output_structure!(EmuellaJ2kJpxInstructionSetV0 {
        instruction_count: one.len(),
        reserved_message_bytes: one.reserved().map_or(0, str::len),
        tick: one.tick,
        repeats: one.repeats.unwrap_or(0),
        repeats_forever: one.repeats.is_none().into(),
    })
}

/// Instruction set `index` of the file, or a refusal.
fn instruction_set_of<'f, 'a>(
    file: &'f JpxFile<'a>,
    index: usize,
) -> Result<&'f JpxInstructionSet<'a>, AbiFailure> {
    instruction_sets(file)
        .nth(index)
        .ok_or_else(|| AbiFailure::invalid("the file has no instruction set of this number"))
}

fn instruction(one: Option<JpxInstruction>) -> EmuellaJ2kJpxInstructionV0 {
    let Some(one) = one else {
        return output_structure!(EmuellaJ2kJpxInstructionV0 { is_reserved: 1 });
    };
    let (width, height) = one.size.unwrap_or((0, 0));
    output_structure!(EmuellaJ2kJpxInstructionV0 {
        x: one.offset.0,
        y: one.offset.1,
        width,
        height,
        crop_x: one.crop.map_or(0, |crop| crop.x),
        crop_y: one.crop.map_or(0, |crop| crop.y),
        crop_width: one.crop.map_or(0, |crop| crop.width),
        crop_height: one.crop.map_or(0, |crop| crop.height),
        life: one.life.unwrap_or(0),
        next_use: one.next_use,
        has_size: one.size.is_some().into(),
        has_crop: one.crop.is_some().into(),
        persists: one.persist.into(),
        waits: one.life.is_none().into(),
        quarter_turns: one.rotation.quarter_turns,
        flipped: one.rotation.flipped.into(),
    })
}

/// Refuse a number that no codestream of the file has.
fn check_codestream(file: &JpxFile<'_>, index: usize) -> Result<(), AbiFailure> {
    require(index < file.codestreams.len(), || {
        "the file has no codestream of this number".into()
    })
}

/// Refuse a number that no layer of the file has.
fn check_layer(file: &JpxFile<'_>, index: usize) -> Result<(), AbiFailure> {
    require(index < file.layer_count(), || {
        "the file has no compositing layer of this number".into()
    })
}

/// The components that the Image Header box of a codestream states.
fn component_count(file: &JpxFile<'_>, index: usize) -> u16 {
    file.image_header(index).map_or(0, |image| image.components)
}

fn codestream(file: &JpxFile<'_>, index: usize) -> EmuellaJ2kJpxCodestreamV0 {
    let (kind, offset, length, fragments) = match &file.codestreams[index] {
        JpxCodestream::Contiguous { offset, length } => {
            (EMUELLA_J2K_JPX_CODESTREAM_CONTIGUOUS, *offset, *length, 0)
        }
        JpxCodestream::Fragmented(fragments) => {
            (EMUELLA_J2K_JPX_CODESTREAM_FRAGMENTED, 0, 0, fragments.len())
        }
        _ => (EMUELLA_J2K_JPX_OTHER, 0, 0, 0),
    };
    let image = file.image_header(index);
    let palette = file.palette(index);
    let mapping = file.component_mapping(index);
    output_structure!(EmuellaJ2kJpxCodestreamV0 {
        offset,
        length,
        fragment_count: fragments,
        palette_bytes: palette.map_or(0, |one| one.values.len()),
        component_mapping_count: mapping.map_or(0, <[_]>::len),
        width: image.map_or(0, |one| one.width),
        height: image.map_or(0, |one| one.height),
        component_count: component_count(file, index),
        palette_entry_count: palette.map_or(0, |one| one.entries),
        // The box has a byte for this.
        palette_column_count: palette.map_or(0, |one| one.columns.len() as u16),
        kind,
        has_image_header: image.is_some().into(),
        sample_format: sample_format(image.and_then(|one| one.sample_format)),
        compression_type: image.map_or(0, |one| one.compression_type),
        unknown_color_space: image.is_some_and(|one| one.unknown_color_space).into(),
        intellectual_property: image.is_some_and(|one| one.intellectual_property).into(),
        has_palette: palette.is_some().into(),
        has_component_mapping: mapping.is_some().into(),
    })
}

fn fragment(one: &JpxFragment) -> EmuellaJ2kJpxFragmentV0 {
    EmuellaJ2kJpxFragmentV0 {
        offset: one.offset,
        length: one.length,
        data_reference: one.data_reference,
        reserved_half: 0,
    }
}

fn channel_source(one: &JpxChannelSource) -> EmuellaJ2kFileChannelSourceV0 {
    let (kind, component, column) = match *one {
        JpxChannelSource::Component(component) => {
            (EMUELLA_J2K_CHANNEL_SOURCE_COMPONENT, component, 0)
        }
        JpxChannelSource::Palette { component, column } => {
            (EMUELLA_J2K_CHANNEL_SOURCE_PALETTE, component, column)
        }
        _ => (EMUELLA_J2K_JPX_OTHER, 0, 0),
    };
    EmuellaJ2kFileChannelSourceV0 {
        component,
        column: column.into(),
        kind,
        reserved_byte: 0,
    }
}

fn layer(file: &JpxFile<'_>, index: usize) -> EmuellaJ2kJpxLayerV0 {
    let channels = file.channel_definitions(index);
    let formats = file.pixel_formats(index);
    let registration = file.registration(index);
    let (grid_x, grid_y) = registration.map_or((0, 0), |one| one.grid);
    let (opacity, key_channels, key) = match file.opacity(index) {
        None => (EMUELLA_J2K_JPX_OPACITY_NONE, 0, 0),
        Some(JpxOpacity::LastChannel) => (EMUELLA_J2K_JPX_OPACITY_LAST_CHANNEL, 0, 0),
        Some(JpxOpacity::PremultipliedLastChannel) => {
            (EMUELLA_J2K_JPX_OPACITY_PREMULTIPLIED_LAST_CHANNEL, 0, 0)
        }
        Some(JpxOpacity::ChromaKey { channels, values }) => {
            (EMUELLA_J2K_JPX_OPACITY_CHROMA_KEY, *channels, values.len())
        }
        Some(_) => (EMUELLA_J2K_JPX_OTHER, 0, 0),
    };
    let resolution = file.resolution(index);
    let (has_capture, capture) = jpx_resolution(resolution.and_then(|one| one.capture));
    let (has_display, display) = jpx_resolution(resolution.and_then(|one| one.default_display));
    output_structure!(EmuellaJ2kJpxLayerV0 {
        codestream_count: file.layer_codestreams(index).len(),
        color_count: file.color_specifications(index).len(),
        channel_definition_count: channels.map_or(0, <[_]>::len),
        registration_count: registration.map_or(0, |one| one.codestreams.len()),
        pixel_format_count: formats.map_or(0, <[_]>::len),
        chroma_key_bytes: key,
        capture_resolution: capture,
        default_display_resolution: display,
        grid_x,
        grid_y,
        opacity,
        chroma_key_channels: key_channels,
        has_channel_definitions: channels.is_some().into(),
        has_registration: registration.is_some().into(),
        has_pixel_formats: formats.is_some().into(),
        has_capture_resolution: has_capture,
        has_default_display_resolution: has_display,
    })
}

fn jpx_resolution(one: Option<JpxGridResolution>) -> (u8, EmuellaJ2kGridResolutionV0) {
    let one = one.map(|one| {
        GridResolution::new(
            (
                one.vertical_numerator,
                one.vertical_denominator,
                one.vertical_exponent,
            ),
            (
                one.horizontal_numerator,
                one.horizontal_denominator,
                one.horizontal_exponent,
            ),
        )
    });
    grid_resolution(one.as_ref())
}

/// The profile or the parameters of a colour specification.
fn color_data<'f>(one: &'f JpxColorSpecification<'_>) -> &'f [u8] {
    match &one.method {
        JpxColorMethod::Enumerated { parameters, .. }
        | JpxColorMethod::Vendor { parameters, .. } => parameters,
        JpxColorMethod::RestrictedIcc(profile) | JpxColorMethod::AnyIcc(profile) => profile,
        _ => &[],
    }
}

fn color(one: &JpxColorSpecification<'_>) -> EmuellaJ2kJpxColorV0 {
    let mut color = output_structure!(EmuellaJ2kJpxColorV0 {
        data_bytes: color_data(one).len(),
        precedence: one.precedence,
        approximation: one.approximation,
    });
    color.method = match one.method {
        JpxColorMethod::Enumerated { space, .. } => {
            color.space = space;
            EMUELLA_J2K_JPX_COLOR_ENUMERATED
        }
        JpxColorMethod::RestrictedIcc(_) => EMUELLA_J2K_JPX_COLOR_RESTRICTED_ICC,
        JpxColorMethod::AnyIcc(_) => EMUELLA_J2K_JPX_COLOR_ANY_ICC,
        JpxColorMethod::Vendor { id, .. } => {
            color.vendor_id = id;
            EMUELLA_J2K_JPX_COLOR_VENDOR
        }
        JpxColorMethod::Parameterized {
            primaries,
            transfer,
            matrix,
            full_range,
        } => {
            (color.primaries, color.transfer, color.matrix) = (primaries, transfer, matrix);
            color.full_range = full_range.into();
            EMUELLA_J2K_JPX_COLOR_PARAMETERIZED
        }
        _ => EMUELLA_J2K_JPX_OTHER,
    };
    color
}

fn channel_definition(one: &JpxChannelDefinition) -> EmuellaJ2kFileChannelDefinitionV0 {
    EmuellaJ2kFileChannelDefinitionV0 {
        channel: one.channel,
        kind: one.kind,
        association: one.association,
    }
}

fn registered(one: &JpxRegisteredCodestream) -> EmuellaJ2kJpxRegistrationV0 {
    EmuellaJ2kJpxRegistrationV0 {
        codestream: one.codestream,
        resolution_x: one.resolution.0,
        resolution_y: one.resolution.1,
        offset_x: one.offset.0,
        offset_y: one.offset.1,
    }
}

fn pixel_format(one: &JpxPixelFormat) -> EmuellaJ2kJpxPixelFormatV0 {
    let (format, bits) = match one.format {
        JpxChannelFormat::Integer => (EMUELLA_J2K_JPX_PIXEL_INTEGER, 0),
        JpxChannelFormat::Mantissa => (EMUELLA_J2K_JPX_PIXEL_MANTISSA, 0),
        JpxChannelFormat::Exponent => (EMUELLA_J2K_JPX_PIXEL_EXPONENT, 0),
        JpxChannelFormat::FixedPoint { fraction_bits } => {
            (EMUELLA_J2K_JPX_PIXEL_FIXED_POINT, fraction_bits)
        }
        JpxChannelFormat::FloatingPoint { mantissa_bits } => {
            (EMUELLA_J2K_JPX_PIXEL_FLOATING_POINT, mantissa_bits)
        }
        _ => (EMUELLA_J2K_JPX_OTHER, 0),
    };
    EmuellaJ2kJpxPixelFormatV0 {
        channel: one.channel,
        bits,
        format,
        reserved_byte: 0,
    }
}

/// What a metadata box has beside its kind, its place and its numbers.
fn metadata_data<'f>(one: &'f JpxMetadataBox<'_>) -> &'f [u8] {
    match &one.contents {
        JpxMetadata::Label(text) => text.as_bytes(),
        JpxMetadata::Identified { data, .. } | JpxMetadata::Contents(data) => data,
        _ => &[],
    }
}

fn metadata(one: &JpxMetadataBox<'_>) -> EmuellaJ2kJpxMetadataV0 {
    let (contents, entities, id) = match &one.contents {
        JpxMetadata::Association => (EMUELLA_J2K_JPX_METADATA_ASSOCIATION, 0, [0; 16]),
        JpxMetadata::Group => (EMUELLA_J2K_JPX_METADATA_GROUP, 0, [0; 16]),
        JpxMetadata::NumberList(numbers) => {
            (EMUELLA_J2K_JPX_METADATA_NUMBER_LIST, numbers.len(), [0; 16])
        }
        JpxMetadata::Label(_) => (EMUELLA_J2K_JPX_METADATA_LABEL, 0, [0; 16]),
        JpxMetadata::Identified { id, .. } => (EMUELLA_J2K_JPX_METADATA_IDENTIFIED, 0, *id),
        JpxMetadata::Contents(_) => (EMUELLA_J2K_JPX_METADATA_CONTENTS, 0, [0; 16]),
        _ => (EMUELLA_J2K_JPX_OTHER, 0, [0; 16]),
    };
    let (place, index, header) = match one.place {
        JpxMetadataPlace::File => (EMUELLA_J2K_JPX_PLACE_FILE, 0, 0),
        JpxMetadataPlace::Jp2Header => (EMUELLA_J2K_JPX_PLACE_JP2_HEADER, 0, 0),
        JpxMetadataPlace::CodestreamHeader(index) => {
            (EMUELLA_J2K_JPX_PLACE_CODESTREAM_HEADER, index, 0)
        }
        JpxMetadataPlace::LayerHeader(index) => (EMUELLA_J2K_JPX_PLACE_LAYER_HEADER, index, 0),
        JpxMetadataPlace::FragmentTable(index) => (EMUELLA_J2K_JPX_PLACE_FRAGMENT_TABLE, index, 0),
        JpxMetadataPlace::MultipleCodestreams => (EMUELLA_J2K_JPX_PLACE_MULTIPLE_CODESTREAMS, 0, 0),
        JpxMetadataPlace::LayerExtension(index) => {
            (EMUELLA_J2K_JPX_PLACE_LAYER_EXTENSION, index, 0)
        }
        JpxMetadataPlace::ExtensionCodestreamHeader { extension, header } => (
            EMUELLA_J2K_JPX_PLACE_EXTENSION_CODESTREAM_HEADER,
            extension,
            header,
        ),
        JpxMetadataPlace::ExtensionLayerHeader { extension, header } => (
            EMUELLA_J2K_JPX_PLACE_EXTENSION_LAYER_HEADER,
            extension,
            header,
        ),
        _ => (EMUELLA_J2K_JPX_OTHER, 0, 0),
    };
    output_structure!(EmuellaJ2kJpxMetadataV0 {
        data_bytes: metadata_data(one).len(),
        entity_count: entities,
        parent: one.parent.unwrap_or(0),
        place_index: index,
        place_header: header,
        id,
        box_type: one.box_type,
        contents,
        place,
        has_parent: one.parent.is_some().into(),
    })
}

fn entity(one: JpxEntity) -> EmuellaJ2kJpxEntityV0 {
    let (kind, number) = match one {
        JpxEntity::RenderedResult => (EMUELLA_J2K_JPX_ENTITY_RENDERED_RESULT, 0),
        JpxEntity::Codestream(number) => (EMUELLA_J2K_JPX_ENTITY_CODESTREAM, number),
        JpxEntity::Layer(number) => (EMUELLA_J2K_JPX_ENTITY_LAYER, number),
        _ => (EMUELLA_J2K_JPX_OTHER, 0),
    };
    EmuellaJ2kJpxEntityV0 {
        number,
        kind,
        reserved_bytes: [0; 3],
    }
}

/// Entry `index` of a list, or a refusal.
fn entry<T>(list: &[T], index: usize) -> Result<&T, AbiFailure> {
    list.get(index)
        .ok_or_else(|| AbiFailure::invalid("the list has no entry of this number"))
}

/// The entries of a list that a caller asks for, all of them or none.
fn part<T>(list: &[T], first: usize, count: usize) -> Result<&[T], AbiFailure> {
    first
        .checked_add(count)
        .and_then(|end| list.get(first..end))
        .ok_or_else(|| beyond_list(first, count, list.len()))
}

fn beyond_list(first: usize, count: usize, length: usize) -> AbiFailure {
    AbiFailure::invalid(format!(
        "{count} entries from {first} are not in a list of {length}"
    ))
}

/// Write the entries of a list that a caller asks for, or none: `entry` makes
/// each of an item. Only those that are asked for are made, since a small file
/// can say that it has billions of layers.
///
/// # Safety
/// The caller supplies exclusive writable storage of `count` structures at
/// `output`, or a null or misaligned pointer, which is refused.
pub(crate) unsafe fn write_list<I, T: Copy>(
    output: *mut T,
    first: usize,
    count: usize,
    items: impl ExactSizeIterator<Item = I>,
    entry: impl Fn(I) -> T,
) -> Result<(), AbiFailure> {
    let length = items.len();
    if first > length || count > length - first {
        return Err(beyond_list(first, count, length));
    }
    for (index, item) in items.skip(first).take(count).enumerate() {
        let item = entry(item);
        // SAFETY: The caller supplies exclusive storage of `count` structures, and `index`
        // is below that.
        unsafe { checked_write(output.wrapping_add(index), item, "list_output") }?;
    }
    Ok(())
}

/// Call `read` with the description of a file, for an export that has its
/// handle.
///
/// # Safety
/// The caller supplies null or an exact live file handle, and a valid optional
/// error slot; `read` upholds its own pointer obligations.
unsafe fn read_jpx_handle(
    file: *const EmuellaJ2kJpxFile,
    error_output: *mut *mut EmuellaJ2kError,
    read: impl FnOnce(&JpxFile<'_>) -> Result<(), AbiFailure>,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        let state = unsafe { handle_ref::<EmuellaJ2kJpxFile, JpxFileState>(file, "jpx_file") }?;
        read(&state.contents.read()?)
    };
    // SAFETY: The caller reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

/// # Safety
/// The caller supplies null, or a readable options structure of the size that
/// its prefix states.
unsafe fn file_options(
    options: *const EmuellaJ2kJpxFileOptionsV0,
) -> Result<(u64, JpxLimits), AbiFailure> {
    // SAFETY: The caller supplies the options structure of a non-null pointer.
    let options = unsafe { optional(options) }?.unwrap_or_default();
    let mut limits = JpxLimits::default();
    if options.max_boxes != 0 {
        limits = limits.with_max_boxes(usize::try_from(options.max_boxes).unwrap_or(usize::MAX));
    }
    if options.max_bytes != 0 {
        limits = limits.with_max_bytes(options.max_bytes);
    }
    let max_file_bytes = match options.max_file_bytes {
        0 => EMUELLA_J2K_CONTAINER_DEFAULT_MAX_FILE_BYTES,
        maximum => maximum,
    };
    Ok((max_file_bytes, limits))
}

#[unsafe(no_mangle)]
/// Open a JPX file, any file whose File Type box lists `jpx `, and describe it.
///
/// The library reads the whole file with one call of the source callback, once
/// its length is known to be within `max_file_bytes`, and keeps the bytes. It
/// does not read or parse the codestreams any further. Every operation on the
/// handle reads the boxes again from those bytes, within the same limits, so
/// ask for the entries of a long list together. `options` may be null.
///
/// `info_output` is filled in when the file is opened, as by
/// `emuella_j2k_jpx_file_info`, and must not be null: its `departure_count` is
/// not 0 when the file breaks rules of the standard. Such a file is opened all
/// the same, and should not be taken for one without fault. No other operation
/// says so again, but for the refusals of a file that leaves a picture in doubt.
///
/// The decoders for JP2 and JPH files also take a JPX file that is one of those
/// too. They give what a reader of those sees, and say nothing of departures.
///
/// A raw codestream and a file that does not list `jpx ` are `UNSUPPORTED`,
/// damage is `INVALID_INPUT`, and a file beyond a limit `RESOURCE_LIMIT`.
///
/// # Safety
/// The obligations of `emuella_j2k_decoder_create` for `source`, `output` and
/// `error_output` apply for the duration of this call only: the handle retains
/// no source, context or callback. A non-null `options` must provide a readable,
/// initialised size/version prefix and, when it advertises the full size, the
/// complete initialised structure, for this call and disjoint from writable
/// outputs. `info_output` must provide writable storage for one structure,
/// disjoint from the rest. The handle belongs to the caller and must be released
/// exactly once with `emuella_j2k_jpx_file_destroy`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_create_positioned(
    source: *const EmuellaJ2kSourceV0,
    options: *const EmuellaJ2kJpxFileOptionsV0,
    output: *mut *mut EmuellaJ2kJpxFile,
    info_output: *mut EmuellaJ2kJpxFileInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "jpx_file_output") }?;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(info_output, Default::default(), "jpx_file_info_output") }?;
        // SAFETY: The export supplies the options of a non-null pointer.
        let (max_file_bytes, limits) = unsafe { file_options(options) }?;
        // SAFETY: The export supplies the complete source descriptor and callback lifetime.
        let source = unsafe { callback_source(source) }?;
        let bytes = materialise(&source, max_file_bytes)?;
        let contents = JpxContents { bytes, limits };
        let info = file_info(&contents.read()?);
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(info_output, info, "jpx_file_info_output") }?;
        let file = Box::into_raw(Box::new(JpxFileState {
            contents: Arc::new(contents),
        }));
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe { checked_write(output, file.cast::<EmuellaJ2kJpxFile>(), "jpx_file_output") }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Describe what a file has.
///
/// # Safety
/// `file` must be null or an exact live handle from this library, kept alive for
/// the call. `output` must provide writable storage for one structure and a
/// non-null `error_output` for one error pointer, disjoint from each other.
pub unsafe extern "C" fn emuella_j2k_jpx_file_info(
    file: *const EmuellaJ2kJpxFile,
    output: *mut EmuellaJ2kJpxFileInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export supplies exclusive, disjoint output storage.
    let read = |file: &JpxFile<'_>| unsafe {
        checked_write(output, file_info(file), "jpx_file_info_output")
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe `count` of the rules that a file breaks, from number `first`, which
/// counts from zero.
///
/// Every function that describes a list of a JPX file takes `first` and `count`
/// so, and writes `count` structures at `output`, or none: entries that the list
/// does not have are `INVALID_ARGUMENT`. With a `count` of 0 it writes nothing,
/// and `output` may be null.
///
/// # Safety
/// `file` must be null or an exact live handle from this library, kept alive for
/// the call. `output` must provide aligned, writable storage for `count`
/// structures and a non-null `error_output` for one error pointer, disjoint from
/// each other and from the handle.
pub unsafe extern "C" fn emuella_j2k_jpx_file_departure(
    file: *const EmuellaJ2kJpxFile,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxDepartureV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let items = file.departures().iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, departure) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy what a file does that breaks rule `index` of
/// `emuella_j2k_jpx_file_departure`, with the clause that has the rule, in
/// English.
///
/// Every function that copies bytes of a JPX file takes a `capacity` below what
/// it copies as `INVALID_ARGUMENT`, before a byte is written. Bytes beyond what
/// it copies are left as they are, and text is UTF-8 without a terminating NUL.
///
/// # Safety
/// `file` must be null or an exact live handle from this library, kept alive for
/// the call. `destination` must provide `capacity` writable bytes, exclusively
/// accessible during the call and disjoint from the handle. A non-null
/// `error_output` must provide writable, disjoint storage for one error pointer.
pub unsafe extern "C" fn emuella_j2k_jpx_file_copy_departure_message(
    file: *const EmuellaJ2kJpxFile,
    index: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let message = departure_message(entry(file.departures(), index)?);
        // SAFETY: The export supplies exclusive writable storage of the capacity.
        unsafe { copy_whole(destination, capacity, message.as_bytes()) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the brands that a file is compatible with, 4 bytes for each of its
/// `compatible_brand_count`.
///
/// # Safety
/// As `emuella_j2k_jpx_file_copy_departure_message`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_copy_compatible_brands(
    file: *const EmuellaJ2kJpxFile,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let brands = file.compatible_brands.as_flattened();
        // SAFETY: The export supplies exclusive writable storage of the capacity.
        unsafe { copy_whole(destination, capacity, brands) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe features that the Reader Requirements box lists: the standard ones,
/// and then those of vendors.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_requirement(
    file: *const EmuellaJ2kJpxFile,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxRequirementV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let all = file.requirements.standard.len() + file.requirements.vendor.len();
        let items = 0..all;
        let entry = |index| requirement(file, index);
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe data references. A fragment has the number of one from 1, and this
/// function counts them from zero.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_data_reference(
    file: *const EmuellaJ2kJpxFile,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxDataReferenceV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let items = file.data_references.iter();
        let entry = |one: &&str| {
            output_structure!(EmuellaJ2kJpxDataReferenceV0 {
                data_bytes: one.len(),
            })
        };
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the URL of data reference `index`, counted from zero. The library does
/// not follow it.
///
/// # Safety
/// As `emuella_j2k_jpx_file_copy_departure_message`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_copy_data_reference(
    file: *const EmuellaJ2kJpxFile,
    index: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let location = entry(&file.data_references, index)?.as_bytes();
        // SAFETY: The export supplies exclusive writable storage of the capacity.
        unsafe { copy_whole(destination, capacity, location) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe layer extensions.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_extension(
    file: *const EmuellaJ2kJpxFile,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxExtensionV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let items = file.extensions.iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, layer_extension) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe compositing groups of layer extension `extension`.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_group(
    file: *const EmuellaJ2kJpxFile,
    extension: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxGroupV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let items = groups(file, extension)?.into_iter();
        let entry = |one| one;
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe instruction sets. They are numbered through the file: those of the
/// composition, and then those of each group of each layer extension.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_instruction_set(
    file: *const EmuellaJ2kJpxFile,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxInstructionSetV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let items = instruction_sets(file).collect::<Vec<_>>().into_iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, instruction_set) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy what instruction set `index` has that the standard reserves, in
/// English.
///
/// # Safety
/// As `emuella_j2k_jpx_file_copy_departure_message`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_copy_reserved_message(
    file: *const EmuellaJ2kJpxFile,
    index: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let message = instruction_set_of(file, index)?.reserved();
        let message = message.unwrap_or_default().as_bytes();
        // SAFETY: The export supplies exclusive writable storage of the capacity.
        unsafe { copy_whole(destination, capacity, message) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe instructions of instruction set `instruction_set`, as
/// `emuella_j2k_jpx_file_instruction_set` numbers the sets. A set can have very
/// many.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_instruction(
    file: *const EmuellaJ2kJpxFile,
    instruction_set: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxInstructionV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let set = instruction_set_of(file, instruction_set)?;
        let items = 0..set.len();
        let entry = |index| instruction(set.instruction(index));
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe where codestreams are, and the image header, palette and component
/// mapping that apply to each.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_codestream(
    file: *const EmuellaJ2kJpxFile,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxCodestreamV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let items = 0..file.codestreams.len();
        let entry = |index| codestream(file, index);
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe fragments of codestream `codestream`, in the order in which they
/// make it.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_fragment(
    file: *const EmuellaJ2kJpxFile,
    codestream: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxFragmentV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_codestream(file, codestream)?;
        let fragments = match &file.codestreams[codestream] {
            JpxCodestream::Fragmented(fragments) => fragments.as_slice(),
            _ => &[],
        };
        let items = fragments.iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, fragment) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Give the format of each of `component_count` components of codestream
/// `codestream`, as its headers state it. One of zero bits is not stated.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_component_format(
    file: *const EmuellaJ2kJpxFile,
    codestream: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kSampleFormatV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_codestream(file, codestream)?;
        let items = 0..component_count(file, codestream);
        let entry = |one| sample_format(file.component_format(codestream, one));
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Give the format of each of `palette_column_count` columns of the palette of
/// codestream `codestream`.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_palette_column(
    file: *const EmuellaJ2kJpxFile,
    codestream: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kSampleFormatV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_codestream(file, codestream)?;
        let columns = file.palette(codestream).map(|one| one.columns.as_slice());
        let items = columns.unwrap_or_default().iter();
        let entry = |one: &JpxSampleFormat| sample_format(Some(*one));
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the values of the palette of codestream `codestream`, entry by entry,
/// each big-endian in as few bytes as its column's precision needs.
///
/// # Safety
/// As `emuella_j2k_jpx_file_copy_departure_message`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_copy_palette(
    file: *const EmuellaJ2kJpxFile,
    codestream: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_codestream(file, codestream)?;
        let values = file.palette(codestream).map(|one| &*one.values);
        // SAFETY: The export supplies exclusive writable storage of the capacity.
        unsafe { copy_whole(destination, capacity, values.unwrap_or_default()) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Give where each channel of codestream `codestream` comes from, in channel
/// order.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_component_mapping(
    file: *const EmuellaJ2kJpxFile,
    codestream: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kFileChannelSourceV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_codestream(file, codestream)?;
        let mapping = file.component_mapping(codestream);
        let items = mapping.unwrap_or_default().iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, channel_source) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe what applies to compositing layers.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_layer(
    file: *const EmuellaJ2kJpxFile,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxLayerV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let items = 0..file.layer_count();
        let entry = |index| layer(file, index);
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Give the numbers of the codestreams that make layer `layer`, in the order of
/// their channels.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_layer_codestream(
    file: *const EmuellaJ2kJpxFile,
    layer: usize,
    first: usize,
    count: usize,
    output: *mut usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_layer(file, layer)?;
        let items = file.layer_codestreams(layer).into_iter();
        let entry = |one| one;
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe colour specifications of layer `layer`.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_color(
    file: *const EmuellaJ2kJpxFile,
    layer: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxColorV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_layer(file, layer)?;
        let items = file.color_specifications(layer).iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, color) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the ICC profile or the parameters of colour specification `index` of
/// layer `layer`.
///
/// # Safety
/// As `emuella_j2k_jpx_file_copy_departure_message`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_copy_color(
    file: *const EmuellaJ2kJpxFile,
    layer: usize,
    index: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_layer(file, layer)?;
        let data = color_data(entry(file.color_specifications(layer), index)?);
        // SAFETY: The export supplies exclusive writable storage of the capacity.
        unsafe { copy_whole(destination, capacity, data) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Give channel definitions of layer `layer`, with the numbers that the file
/// has.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_channel_definition(
    file: *const EmuellaJ2kJpxFile,
    layer: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kFileChannelDefinitionV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_layer(file, layer)?;
        let channels = file.channel_definitions(layer).unwrap_or_default();
        let items = channels.iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, channel_definition) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the colour of layer `layer` that is transparent: the value of each of
/// `chroma_key_channels`, in as many bytes as the channel's precision needs.
///
/// # Safety
/// As `emuella_j2k_jpx_file_copy_departure_message`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_copy_chroma_key(
    file: *const EmuellaJ2kJpxFile,
    layer: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_layer(file, layer)?;
        let key: &[u8] = match file.opacity(layer) {
            Some(JpxOpacity::ChromaKey { values, .. }) => values,
            _ => &[],
        };
        // SAFETY: The export supplies exclusive writable storage of the capacity.
        unsafe { copy_whole(destination, capacity, key) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Give the registration of each codestream of layer `layer`. The numbers are as
/// they are in the file, and `emuella_j2k_jpx_file_layer_codestream` gives the
/// codestreams that they stand for, which differ in a layer extension.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_registration(
    file: *const EmuellaJ2kJpxFile,
    layer: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxRegistrationV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_layer(file, layer)?;
        let codestreams = file
            .registration(layer)
            .map(|one| one.codestreams.as_slice());
        let items = codestreams.unwrap_or_default().iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, registered) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Give pixel formats of layer `layer`.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_pixel_format(
    file: *const EmuellaJ2kJpxFile,
    layer: usize,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxPixelFormatV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        check_layer(file, layer)?;
        let formats = file.pixel_formats(layer).unwrap_or_default();
        let items = formats.iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, pixel_format) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe metadata boxes, each before those inside it.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_metadata(
    file: *const EmuellaJ2kJpxFile,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxMetadataV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let items = file.metadata.iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, metadata) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the data of `count` metadata boxes from number `first`, one after
/// another, each of its `data_bytes`.
///
/// The data are the file's, and are not to be trusted: the library parses no XML
/// and follows no URL.
///
/// # Safety
/// As `emuella_j2k_jpx_file_copy_departure_message`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_copy_metadata(
    file: *const EmuellaJ2kJpxFile,
    first: usize,
    count: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let boxes = part(&file.metadata, first, count)?;
        // The data are at most the file's own bytes and `max_bytes`.
        let needed = boxes.iter().map(|one| metadata_data(one).len()).sum();
        require(capacity >= needed, || {
            format!("destination has {capacity} bytes, and {needed} are needed")
        })?;
        let mut copied = 0;
        for data in boxes.iter().map(metadata_data) {
            // SAFETY: The export supplies exclusive writable storage of the capacity, which
            // has this and all other data.
            unsafe { checked_copy(destination.wrapping_add(copied), data) }?;
            copied += data.len();
        }
        Ok(())
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Give what the numbers of the Number List box at `index` of
/// `emuella_j2k_jpx_file_metadata` stand for.
///
/// In a layer extension they are other codestreams and layers in each
/// repetition, which `repetition` selects, from zero. Elsewhere it must be 0. A
/// metadata box of another kind, a repetition that there is not and a number
/// beyond 32 bits are `INVALID_ARGUMENT`.
///
/// # Safety
/// As `emuella_j2k_jpx_file_departure`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_entities(
    file: *const EmuellaJ2kJpxFile,
    index: usize,
    repetition: u32,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kJpxEntityV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |file: &JpxFile<'_>| {
        let entities = file.entities(index, repetition).ok_or_else(|| {
            AbiFailure::invalid("the file has no number list and repetition of these numbers")
        })?;
        let items = entities.into_iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entity) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_jpx_handle(file, error_output, read) }
}

#[unsafe(no_mangle)]
/// Destroy a file handle. The pictures, images and codestreams that came from it
/// stay as they are.
///
/// # Safety
/// `file` must be null or the exact live handle returned by this library. A
/// non-null handle transfers ownership back exactly once, after every call using
/// it has returned, and must not be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_jpx_file_destroy(file: *mut EmuellaJ2kJpxFile) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kJpxFile, JpxFileState>(file) }
    }));
}

#[cfg(test)]
pub(crate) mod tests;
