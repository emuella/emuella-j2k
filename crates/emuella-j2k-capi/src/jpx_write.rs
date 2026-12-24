//! Writing JPX files from descriptions of the caller's. The contract is
//! `docs/c-abi-safety-contract.md`, under "Writing JPX files".

use super::*;
use emuella_j2k::{
    JpxChannelDefinition, JpxChannelFormat, JpxChannelSource, JpxCodestreamGroup,
    JpxCodestreamHeader, JpxCodestreamItem, JpxCodestreamSource, JpxColorMethod,
    JpxColorSpecification, JpxComposition, JpxContents, JpxCrop, JpxEntity, JpxGridResolution,
    JpxImageHeader, JpxInstruction, JpxInstructionSet, JpxLayerExtension, JpxLayerHeader,
    JpxMetadata, JpxMetadataBox, JpxMetadataPlace, JpxOpacity, JpxPalette, JpxPixelFormat,
    JpxRegisteredCodestream, JpxRegistration, JpxResolution, JpxRotation, JpxSampleFormat,
    JpxVendorFeature, write_jpx,
};
use std::cell::Cell;

/// Most entries of all lists of one JPX file to write, each counted as often as
/// something names it; a C request limit, not codec admission. Bytes such as
/// those of a codestream or a profile are not entries.
pub const EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES: usize = 1 << 20;

#[repr(C)]
#[derive(Clone, Copy)]
/// A codestream to write.
pub struct EmuellaJ2kJpxCodestreamSourceV0 {
    /// One whole codestream, from its SOC marker to its EOC marker.
    pub data: *const u8,
    pub data_bytes: usize,
    /// The lengths of the pieces that it is written in, which are together the
    /// whole codestream.
    pub pieces: *const u32,
    /// Pieces, or zero for a codestream in one box.
    pub piece_count: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A Multiple Codestream box, or a codestream in one.
pub struct EmuellaJ2kJpxCodestreamItemV0 {
    /// The codestream, or null for a box that groups the items which have it as
    /// their parent.
    pub codestream: *const EmuellaJ2kJpxCodestreamSourceV0,
    /// The number in this list of the box that this item is in, when
    /// `has_parent` is one. It is less than that of this item.
    pub parent: usize,
    /// One for an item in a box. A codestream is always in one.
    pub has_parent: u8,
    pub reserved_bytes: [u8; 7],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A piece of a codestream.
pub struct EmuellaJ2kJpxPieceV0 {
    /// The number of the codestream, in the order of the file.
    pub codestream: usize,
    /// The number of the piece in it.
    pub piece: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// What a file says of a codestream. The headers of a file are an array of
/// these, all with the same `struct_size`, which is also the distance from one
/// to the next. One with every field after `reserved` zero is filled in from
/// the codestream itself.
pub struct EmuellaJ2kJpxCodestreamHeaderV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The format of each component, where they differ.
    pub component_formats: *const EmuellaJ2kSampleFormatV0,
    pub component_format_count: usize,
    /// The format of each palette column.
    pub palette_columns: *const EmuellaJ2kSampleFormatV0,
    /// Palette columns, or zero for no palette.
    pub palette_column_count: usize,
    /// The entries of the palette, row by row, each value in as many bytes as
    /// its column needs, the most significant first.
    pub palette_values: *const u8,
    pub palette_bytes: usize,
    /// What each channel is.
    pub component_mapping: *const EmuellaJ2kFileChannelSourceV0,
    /// Channels, or zero for no component mapping.
    pub component_mapping_count: usize,
    /// The size of the codestream, when `has_image_header` is one. Without an
    /// image header this and the fields up to `intellectual_property` are zero.
    pub width: u32,
    pub height: u32,
    pub component_count: u16,
    pub palette_entry_count: u16,
    /// The format of every component, or zero bits where they differ.
    pub sample_format: EmuellaJ2kSampleFormatV0,
    pub unknown_color_space: u8,
    pub intellectual_property: u8,
    /// One where the image header is given. The library makes it otherwise, but
    /// not where a transform of Part 2 makes the components.
    pub has_image_header: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A colour specification to write.
pub struct EmuellaJ2kJpxColorSourceV0 {
    /// What it is, as reading gives it. A JPX file has to state its
    /// `approximation`, which is 1 for an exact one.
    pub color: *const EmuellaJ2kJpxColorV0,
    /// The `data_bytes` of the profile or the parameters.
    pub data: *const u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// What a file says of a compositing layer. The headers of a file are an array
/// of these, all with the same `struct_size`, which is also the distance from
/// one to the next. A list without entries, and no opacity or resolution, leave
/// the layer what the header for all layers has.
pub struct EmuellaJ2kJpxLayerHeaderV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub colors: *const EmuellaJ2kJpxColorSourceV0,
    pub color_count: usize,
    pub channel_definitions: *const EmuellaJ2kFileChannelDefinitionV0,
    pub channel_definition_count: usize,
    /// How each of its codestreams lies on its grid.
    pub registration: *const EmuellaJ2kJpxRegistrationV0,
    /// Its codestreams, or zero for the one that has the number of the layer.
    pub registration_count: usize,
    pub pixel_formats: *const EmuellaJ2kJpxPixelFormatV0,
    pub pixel_format_count: usize,
    /// The transparent colour: a value for each channel, in as many bytes as
    /// its samples need, the most significant first.
    pub chroma_key: *const u8,
    pub chroma_key_bytes: usize,
    /// Zero without `has_capture_resolution`.
    pub capture_resolution: EmuellaJ2kGridResolutionV0,
    /// Zero without `has_default_display_resolution`.
    pub default_display_resolution: EmuellaJ2kGridResolutionV0,
    /// Fractional points between two grid points of the layer, or zero without
    /// a registration.
    pub grid_x: u16,
    pub grid_y: u16,
    /// An `EMUELLA_J2K_JPX_OPACITY_*` value.
    pub opacity: u8,
    /// The channels that the transparent colour has, or zero without one.
    pub chroma_key_channels: u8,
    pub has_capture_resolution: u8,
    pub has_default_display_resolution: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// An Instruction Set box to write.
pub struct EmuellaJ2kJpxInstructionSetSourceV0 {
    /// What it is, as reading gives it. Its `tick` is zero when no instruction
    /// has a `life`, a `next_use` or `persists`.
    pub set: *const EmuellaJ2kJpxInstructionSetV0,
    /// Its `instruction_count` instructions, all with the same `struct_size`,
    /// which is also the distance from one to the next.
    pub instructions: *const EmuellaJ2kJpxInstructionV0,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A picture that instructions make of the layers.
pub struct EmuellaJ2kJpxCompositionV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub instruction_sets: *const EmuellaJ2kJpxInstructionSetSourceV0,
    pub instruction_set_count: usize,
    pub width: u32,
    pub height: u32,
    /// How many times it is repeated, at most 254.
    pub repeats: u8,
    /// One when it is repeated without end, and `repeats` is zero.
    pub repeats_forever: u8,
    pub reserved_bytes: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A compositing group of a layer extension.
pub struct EmuellaJ2kJpxGroupSourceV0 {
    /// The headers of its layers, one at least.
    pub layer_headers: *const EmuellaJ2kJpxLayerHeaderV0,
    pub layer_header_count: usize,
    /// What a presentation thread does with them.
    pub instruction_sets: *const EmuellaJ2kJpxInstructionSetSourceV0,
    /// Zero for no presentation thread, which only the last group can have.
    pub instruction_set_count: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A Compositing Layer Extensions box to write. The extensions of a file are an
/// array of these, all with the same `struct_size`, which is also the distance
/// from one to the next.
pub struct EmuellaJ2kJpxExtensionSourceV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The headers of the codestreams of one repetition.
    pub codestream_headers: *const EmuellaJ2kJpxCodestreamHeaderV0,
    pub codestream_header_count: usize,
    pub groups: *const EmuellaJ2kJpxGroupSourceV0,
    pub group_count: usize,
    /// How many times the box stands for its codestreams and layers, one at
    /// least.
    pub repetitions: u32,
    /// The pictures of each presentation thread, when `has_frames` is one. Only
    /// the last extension can leave them out.
    pub frames: u32,
    /// The millisecond at which each thread shows its first picture, or zero
    /// without a thread.
    pub start: u32,
    pub has_frames: u8,
    pub reserved_bytes: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A metadata box to write.
pub struct EmuellaJ2kJpxMetadataSourceV0 {
    /// What it is, as reading gives it.
    pub metadata: *const EmuellaJ2kJpxMetadataV0,
    /// Its `data_bytes`.
    pub data: *const u8,
    /// Its `entity_count` entities.
    pub entities: *const EmuellaJ2kJpxEntityV0,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A feature of a vendor that a reader needs.
pub struct EmuellaJ2kJpxVendorFeatureV0 {
    pub id: [u8; 16],
    /// One where the feature is needed to display the file, and not only to
    /// understand all of it.
    pub display: u8,
    pub reserved_bytes: [u8; 7],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// What a JPX file is to have. Lists without entries and null pointers to
/// single structures are left out, but for the headers of codestreams, which
/// the library completes.
pub struct EmuellaJ2kJpxContentsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The codestreams that are in no group, one at least.
    pub codestreams: *const EmuellaJ2kJpxCodestreamSourceV0,
    pub codestream_count: usize,
    /// The groups of codestreams, each with what is in it. Their codestreams
    /// have the numbers after the others.
    pub codestream_groups: *const EmuellaJ2kJpxCodestreamItemV0,
    /// Groups and the codestreams in them.
    pub codestream_group_count: usize,
    /// The order in which all pieces of codestreams are written.
    pub piece_order: *const EmuellaJ2kJpxPieceV0,
    /// Pieces, or zero for their own order.
    pub piece_order_count: usize,
    /// What the file says of every codestream without a header that differs, or
    /// null.
    pub default_codestream_header: *const EmuellaJ2kJpxCodestreamHeaderV0,
    /// What the file says of every layer without a header that differs, or
    /// null. A file needs a colour for each layer, here or in its own header.
    pub default_layer_header: *const EmuellaJ2kJpxLayerHeaderV0,
    pub codestream_headers: *const EmuellaJ2kJpxCodestreamHeaderV0,
    /// None, or one for each codestream that no extension has.
    pub codestream_header_count: usize,
    pub layer_headers: *const EmuellaJ2kJpxLayerHeaderV0,
    /// Layers, or zero for one of each codestream.
    pub layer_header_count: usize,
    /// The picture that the file shows, or null for its layers one by one.
    pub composition: *const EmuellaJ2kJpxCompositionV0,
    pub extensions: *const EmuellaJ2kJpxExtensionSourceV0,
    pub extension_count: usize,
    pub metadata: *const EmuellaJ2kJpxMetadataSourceV0,
    pub metadata_count: usize,
    /// Numbers of standard features that metadata need, which the library does
    /// not find itself.
    pub stated_features: *const u16,
    pub stated_feature_count: usize,
    pub vendor_features: *const EmuellaJ2kJpxVendorFeatureV0,
    pub vendor_feature_count: usize,
    /// One to state that the file is of the JPX baseline, which is checked.
    pub baseline: u8,
    pub reserved_bytes: [u8; 7],
}

impl ForeignData for EmuellaJ2kJpxCodestreamSourceV0 {}
impl ForeignData for EmuellaJ2kJpxCodestreamItemV0 {}
impl ForeignData for EmuellaJ2kJpxPieceV0 {}
impl ForeignData for EmuellaJ2kJpxColorSourceV0 {}
impl ForeignData for EmuellaJ2kJpxRegistrationV0 {}
impl ForeignData for EmuellaJ2kJpxPixelFormatV0 {}
impl ForeignData for EmuellaJ2kJpxInstructionSetSourceV0 {}
impl ForeignData for EmuellaJ2kJpxGroupSourceV0 {}
impl ForeignData for EmuellaJ2kJpxMetadataSourceV0 {}
impl ForeignData for EmuellaJ2kJpxEntityV0 {}
impl ForeignData for EmuellaJ2kJpxVendorFeatureV0 {}

input_structure!(
    EmuellaJ2kJpxCodestreamHeaderV0,
    "codestream_header",
    |value| value.reserved_byte == 0
);
input_structure!(EmuellaJ2kJpxColorV0, "color", |value| {
    value.reserved_bytes == [0; 2]
});
input_structure!(EmuellaJ2kJpxLayerHeaderV0, "layer_header", |_value| true);
input_structure!(EmuellaJ2kJpxInstructionSetV0, "instruction_set", |value| {
    value.reserved_byte == 0
});
input_structure!(EmuellaJ2kJpxInstructionV0, "instruction", |value| {
    value.reserved_byte == 0
});
input_structure!(EmuellaJ2kJpxCompositionV0, "composition", |value| {
    value.reserved_bytes == [0; 6]
});
input_structure!(EmuellaJ2kJpxExtensionSourceV0, "extension", |value| {
    value.reserved_bytes == [0; 3]
});
input_structure!(EmuellaJ2kJpxMetadataV0, "metadata", |value| {
    value.reserved_byte == 0
});
input_structure!(EmuellaJ2kJpxContentsV0, "contents", |value| {
    value.reserved_bytes == [0; 7]
});

/// Refuse values beside the choice that would leave them unused.
fn unused(zero: bool, name: &'static str) -> Result<(), AbiFailure> {
    require(zero, || {
        format!("{name} fields that nothing would use must be zero")
    })
}

/// A list of the facade, where the caller's has entries.
fn some<T>(list: Vec<T>) -> Option<Vec<T>> {
    (!list.is_empty()).then_some(list)
}

fn sample_format(raw: &EmuellaJ2kSampleFormatV0) -> Result<JpxSampleFormat, AbiFailure> {
    let signed = flag(raw.is_signed, "is_signed")?;
    Ok(JpxSampleFormat::new(raw.bits_per_sample, signed))
}

fn channel_source(raw: &EmuellaJ2kFileChannelSourceV0) -> Result<JpxChannelSource, AbiFailure> {
    let component = raw.component;
    let one = match raw.kind {
        EMUELLA_J2K_CHANNEL_SOURCE_COMPONENT => {
            unused(raw.column == 0, "component mapping")?;
            JpxChannelSource::Component(component)
        }
        EMUELLA_J2K_CHANNEL_SOURCE_PALETTE => JpxChannelSource::Palette {
            component,
            column: u8::try_from(raw.column)
                .map_err(|_| AbiFailure::invalid("a palette column exceeds 255"))?,
        },
        _ => return Err(unknown("component mapping kind")),
    };
    require(raw.reserved_byte == 0, || {
        "component mapping reserved field must be zero".into()
    })?;
    Ok(one)
}

fn registered(raw: &EmuellaJ2kJpxRegistrationV0) -> JpxRegisteredCodestream {
    JpxRegisteredCodestream::new(
        raw.codestream,
        (raw.resolution_x, raw.resolution_y),
        (raw.offset_x, raw.offset_y),
    )
}

fn pixel_format(raw: &EmuellaJ2kJpxPixelFormatV0) -> Result<JpxPixelFormat, AbiFailure> {
    let (format, has_bits) = match raw.format {
        EMUELLA_J2K_JPX_PIXEL_INTEGER => (JpxChannelFormat::Integer, false),
        EMUELLA_J2K_JPX_PIXEL_MANTISSA => (JpxChannelFormat::Mantissa, false),
        EMUELLA_J2K_JPX_PIXEL_EXPONENT => (JpxChannelFormat::Exponent, false),
        EMUELLA_J2K_JPX_PIXEL_FIXED_POINT => (
            JpxChannelFormat::FixedPoint {
                fraction_bits: raw.bits,
            },
            true,
        ),
        EMUELLA_J2K_JPX_PIXEL_FLOATING_POINT => (
            JpxChannelFormat::FloatingPoint {
                mantissa_bits: raw.bits,
            },
            true,
        ),
        _ => return Err(unknown("pixel format")),
    };
    unused(has_bits || raw.bits == 0, "pixel format")?;
    require(raw.reserved_byte == 0, || {
        "pixel format reserved field must be zero".into()
    })?;
    Ok(JpxPixelFormat::new(raw.channel, format))
}

fn grid(
    given: u8,
    raw: &EmuellaJ2kGridResolutionV0,
) -> Result<Option<JpxGridResolution>, AbiFailure> {
    Ok(resolution(given, raw)?.map(|_| JpxGridResolution {
        vertical_numerator: raw.vertical_numerator,
        vertical_denominator: raw.vertical_denominator,
        horizontal_numerator: raw.horizontal_numerator,
        horizontal_denominator: raw.horizontal_denominator,
        vertical_exponent: raw.vertical_exponent,
        horizontal_exponent: raw.horizontal_exponent,
    }))
}

fn instruction(raw: &EmuellaJ2kJpxInstructionV0) -> Result<JpxInstruction, AbiFailure> {
    require(raw.is_reserved == 0, || {
        "an instruction that the standard reserves cannot be written".into()
    })?;
    let mut one = JpxInstruction::default()
        .with_offset((raw.x, raw.y))
        .with_persist(flag(raw.persists, "persists")?)
        .with_next_use(raw.next_use)
        .with_rotation(JpxRotation::new(
            raw.quarter_turns,
            flag(raw.flipped, "flipped")?,
        ));
    one = if flag(raw.waits, "waits")? {
        unused(raw.life == 0, "instruction")?;
        one.with_life(None)
    } else {
        one.with_life(Some(raw.life))
    };
    let size = (raw.width, raw.height);
    if flag(raw.has_size, "has_size")? {
        one = one.with_size(size);
    } else {
        unused(size == (0, 0), "instruction")?;
    }
    let crop = [raw.crop_x, raw.crop_y, raw.crop_width, raw.crop_height];
    if flag(raw.has_crop, "has_crop")? {
        let [x, y, width, height] = crop;
        one = one.with_crop(JpxCrop::new(x, y, width, height));
    } else {
        unused(crop == [0; 4], "instruction")?;
    }
    Ok(one)
}

/// How often something is repeated once it has been executed.
fn repeats<T: Copy + Default + PartialEq>(
    repeats: T,
    forever: u8,
) -> Result<Option<T>, AbiFailure> {
    if flag(forever, "repeats_forever")? {
        unused(repeats == T::default(), "repeats")?;
        return Ok(None);
    }
    Ok(Some(repeats))
}

fn place(raw: &EmuellaJ2kJpxMetadataV0) -> Result<JpxMetadataPlace, AbiFailure> {
    let (index, header) = (raw.place_index, raw.place_header);
    let (place, used) = match raw.place {
        EMUELLA_J2K_JPX_PLACE_FILE => (JpxMetadataPlace::File, 0),
        EMUELLA_J2K_JPX_PLACE_JP2_HEADER => (JpxMetadataPlace::Jp2Header, 0),
        EMUELLA_J2K_JPX_PLACE_CODESTREAM_HEADER => (JpxMetadataPlace::CodestreamHeader(index), 1),
        EMUELLA_J2K_JPX_PLACE_LAYER_HEADER => (JpxMetadataPlace::LayerHeader(index), 1),
        EMUELLA_J2K_JPX_PLACE_FRAGMENT_TABLE => (JpxMetadataPlace::FragmentTable(index), 1),
        EMUELLA_J2K_JPX_PLACE_MULTIPLE_CODESTREAMS => (JpxMetadataPlace::MultipleCodestreams, 0),
        EMUELLA_J2K_JPX_PLACE_LAYER_EXTENSION => (JpxMetadataPlace::LayerExtension(index), 1),
        EMUELLA_J2K_JPX_PLACE_EXTENSION_CODESTREAM_HEADER => (
            JpxMetadataPlace::ExtensionCodestreamHeader {
                extension: index,
                header,
            },
            2,
        ),
        EMUELLA_J2K_JPX_PLACE_EXTENSION_LAYER_HEADER => (
            JpxMetadataPlace::ExtensionLayerHeader {
                extension: index,
                header,
            },
            2,
        ),
        _ => return Err(unknown("metadata place")),
    };
    let zero = (used >= 1 || index == 0) && (used == 2 || header == 0);
    unused(zero, "metadata place")?;
    Ok(place)
}

fn entity(raw: &EmuellaJ2kJpxEntityV0) -> Result<JpxEntity, AbiFailure> {
    require(raw.reserved_bytes == [0; 3], || {
        "entity reserved fields must be zero".into()
    })?;
    Ok(match raw.kind {
        EMUELLA_J2K_JPX_ENTITY_RENDERED_RESULT => {
            unused(raw.number == 0, "entity")?;
            JpxEntity::RenderedResult
        }
        EMUELLA_J2K_JPX_ENTITY_CODESTREAM => JpxEntity::Codestream(raw.number),
        EMUELLA_J2K_JPX_ENTITY_LAYER => JpxEntity::Layer(raw.number),
        _ => return Err(unknown("entity kind")),
    })
}

/// The groups of a list in which each item says what it is in.
fn codestream_groups<'call>(
    items: Vec<(Option<JpxCodestreamSource<'call>>, Option<usize>)>,
) -> Result<Vec<JpxCodestreamGroup<'call>>, AbiFailure> {
    // The items of each group, or nothing for a codestream, and how many
    // groups each is in.
    let mut depths: Vec<Option<usize>> = Vec::with_capacity(items.len());
    for (source, parent) in &items {
        let depth = match parent {
            None => Some(0),
            Some(parent) => depths.get(*parent).copied().flatten(),
        };
        let depth = depth.ok_or_else(|| {
            AbiFailure::invalid("a codestream group is in a group that comes before it")
        })?;
        // The facade refuses the deepest of these, and no deeper one is made,
        // as it would be dropped group in group.
        require(source.is_some() || depth <= 32, || {
            "groups of codestreams are at most 32 deep".into()
        })?;
        require(source.is_none() || parent.is_some(), || {
            "a codestream in no group is in the list of codestreams".into()
        })?;
        depths.push(source.is_none().then_some(depth + 1));
    }
    // From the last, so that a group has all that is in it, in reverse.
    let mut within: Vec<Vec<JpxCodestreamItem<'call>>> = Vec::new();
    within.resize_with(items.len(), Vec::new);
    let mut groups = Vec::new();
    for (index, (source, parent)) in items.into_iter().enumerate().rev() {
        let mut inside = std::mem::take(&mut within[index]);
        inside.reverse();
        let group = JpxCodestreamGroup::new(inside);
        match (source, parent) {
            (Some(source), Some(parent)) => {
                within[parent].push(JpxCodestreamItem::Codestream(source));
            }
            (_, Some(parent)) => within[parent].push(JpxCodestreamItem::Group(group)),
            (_, None) => groups.push(group),
        }
    }
    groups.reverse();
    Ok(groups)
}

/// The caller's description. What is made of it borrows the bytes of
/// codestreams, profiles and metadata, and has copies of the lists, whose
/// entries are counted: several descriptions may name one list, so that a small
/// caller's structure could stand for any number of them.
struct Description<'call> {
    call: &'call ForeignCall,
    entries_left: Cell<usize>,
}

impl<'call> Description<'call> {
    fn count(&self, count: usize) -> Result<(), AbiFailure> {
        let left = self.entries_left.get().checked_sub(count).ok_or_else(|| {
            AbiFailure::invalid(format!(
                "the lists of a JPX file have at most {EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES} \
                 entries together"
            ))
        })?;
        self.entries_left.set(left);
        Ok(())
    }

    /// # Safety
    /// As [`ForeignCall::slice`].
    unsafe fn bytes(
        &self,
        pointer: *const u8,
        count: usize,
        name: &'static str,
    ) -> Result<&'call [u8], AbiFailure> {
        // SAFETY: The caller supplies the initialised bytes that it counts.
        unsafe { self.call.slice(pointer, count, name) }
    }

    /// # Safety
    /// As [`ForeignCall::slice`] where the entries left admit `count`.
    unsafe fn list<T: ForeignData>(
        &self,
        pointer: *const T,
        count: usize,
        name: &'static str,
    ) -> Result<&'call [T], AbiFailure> {
        self.count(count)?;
        // SAFETY: The caller supplies the array of a count that is admitted.
        unsafe { self.call.slice(pointer, count, name) }
    }

    /// The structures of an array whose first says how far apart they are.
    ///
    /// # Safety
    /// As [`versioned`] for each of the `count` structures that the entries left
    /// admit, as far apart as the size that the first states.
    unsafe fn structures<T: Versioned>(
        &self,
        pointer: *const T,
        count: usize,
    ) -> Result<Vec<T>, AbiFailure> {
        self.count(count)?;
        let mut structures = Vec::with_capacity(count);
        let mut stride = 0;
        for index in 0..count {
            // SAFETY: The caller supplies `count` structures, each as large as the first
            // says, and their extent fits the address space.
            let one = unsafe { versioned(pointer.wrapping_byte_add(index * stride)) }?;
            if index == 0 {
                stride = one.stated_size();
                check_extent(pointer as usize, count, stride, T::NAME)?;
            }
            require(one.stated_size() == stride, || {
                format!("every {} must have one struct_size", T::NAME)
            })?;
            structures.push(one);
        }
        Ok(structures)
    }

    /// # Safety
    /// The caller supplies the arrays that the source counts.
    unsafe fn codestream(
        &self,
        raw: &EmuellaJ2kJpxCodestreamSourceV0,
    ) -> Result<JpxCodestreamSource<'call>, AbiFailure> {
        // SAFETY: The caller supplies the bytes of the codestream.
        let bytes = unsafe { self.bytes(raw.data, raw.data_bytes, "codestream data") }?;
        // SAFETY: The caller supplies the lengths that the source counts.
        let pieces = unsafe { self.list(raw.pieces, raw.piece_count, "codestream pieces") }?;
        Ok(JpxCodestreamSource::new(bytes).with_pieces(pieces.to_vec()))
    }

    /// # Safety
    /// The caller supplies the arrays that the header counts.
    unsafe fn codestream_header(
        &self,
        raw: &EmuellaJ2kJpxCodestreamHeaderV0,
    ) -> Result<JpxCodestreamHeader<'call>, AbiFailure> {
        let mut header = JpxCodestreamHeader::default();
        let unknown = flag(raw.unknown_color_space, "unknown_color_space")?;
        let rights = flag(raw.intellectual_property, "intellectual_property")?;
        let format = &raw.sample_format;
        if flag(raw.has_image_header, "has_image_header")? {
            let format = match format.bits_per_sample {
                0 => {
                    unused(format.is_signed == 0, "codestream header")?;
                    None
                }
                _ => Some(sample_format(format)?),
            };
            let image = JpxImageHeader::new(raw.width, raw.height, raw.component_count, format)
                .with_unknown_color_space(unknown)
                .with_intellectual_property(rights);
            header.image = Some(image);
        } else {
            let zero = (raw.width, raw.height, raw.component_count) == (0, 0, 0)
                && (format.bits_per_sample, format.is_signed) == (0, 0)
                && !unknown
                && !rights;
            unused(zero, "codestream header")?;
        }
        // SAFETY: The caller supplies the formats that the header counts.
        let formats = unsafe {
            self.list(
                raw.component_formats,
                raw.component_format_count,
                "component formats",
            )
        }?;
        header.component_formats = some(
            formats
                .iter()
                .map(sample_format)
                .collect::<Result<_, _>>()?,
        );
        // SAFETY: The caller supplies the formats of the columns that the header counts.
        let columns = unsafe {
            self.list(
                raw.palette_columns,
                raw.palette_column_count,
                "palette columns",
            )
        }?;
        if columns.is_empty() {
            let zero = (raw.palette_entry_count, raw.palette_bytes) == (0, 0);
            unused(zero, "palette")?;
        } else {
            // SAFETY: The caller supplies the bytes of the palette.
            let values =
                unsafe { self.bytes(raw.palette_values, raw.palette_bytes, "palette values") }?;
            let columns = columns
                .iter()
                .map(sample_format)
                .collect::<Result<_, _>>()?;
            header.palette = Some(JpxPalette::new(raw.palette_entry_count, columns, values));
        }
        // SAFETY: The caller supplies the sources of the channels that the header counts.
        let mapping = unsafe {
            self.list(
                raw.component_mapping,
                raw.component_mapping_count,
                "component mapping",
            )
        }?;
        header.component_mapping = some(
            mapping
                .iter()
                .map(channel_source)
                .collect::<Result<_, _>>()?,
        );
        Ok(header)
    }

    /// # Safety
    /// The caller supplies the headers, as [`Self::structures`] asks, and what
    /// they name.
    unsafe fn codestream_headers(
        &self,
        pointer: *const EmuellaJ2kJpxCodestreamHeaderV0,
        count: usize,
    ) -> Result<Vec<JpxCodestreamHeader<'call>>, AbiFailure> {
        // SAFETY: The caller supplies the headers that it counts.
        let headers = unsafe { self.structures(pointer, count) }?;
        headers
            .iter()
            // SAFETY: The caller supplies what each header names.
            .map(|raw| unsafe { self.codestream_header(raw) })
            .collect()
    }

    /// # Safety
    /// The caller supplies the specification and its data.
    unsafe fn color(
        &self,
        source: &EmuellaJ2kJpxColorSourceV0,
    ) -> Result<JpxColorSpecification<'call>, AbiFailure> {
        // SAFETY: The caller supplies the structure.
        let raw = unsafe { versioned(source.color) }?;
        // SAFETY: The caller supplies the bytes that the structure counts.
        let data = unsafe { self.bytes(source.data, raw.data_bytes, "color data") }?;
        let points = (raw.primaries, raw.transfer, raw.matrix);
        let full_range = flag(raw.full_range, "full_range")?;
        let method = match raw.method {
            EMUELLA_J2K_JPX_COLOR_ENUMERATED => JpxColorMethod::Enumerated {
                space: raw.space,
                parameters: data.into(),
            },
            EMUELLA_J2K_JPX_COLOR_RESTRICTED_ICC => JpxColorMethod::RestrictedIcc(data.into()),
            EMUELLA_J2K_JPX_COLOR_ANY_ICC => JpxColorMethod::AnyIcc(data.into()),
            EMUELLA_J2K_JPX_COLOR_VENDOR => JpxColorMethod::Vendor {
                id: raw.vendor_id,
                parameters: data.into(),
            },
            EMUELLA_J2K_JPX_COLOR_PARAMETERIZED => JpxColorMethod::Parameterized {
                primaries: raw.primaries,
                transfer: raw.transfer,
                matrix: raw.matrix,
                full_range,
            },
            _ => return Err(unknown("color method")),
        };
        let is = |method| raw.method == method;
        let zero = (is(EMUELLA_J2K_JPX_COLOR_ENUMERATED) || raw.space == 0)
            && (is(EMUELLA_J2K_JPX_COLOR_VENDOR) || raw.vendor_id == [0; 16])
            && if is(EMUELLA_J2K_JPX_COLOR_PARAMETERIZED) {
                data.is_empty()
            } else {
                points == (0, 0, 0) && !full_range
            };
        unused(zero, "color")?;
        Ok(JpxColorSpecification::new(method)
            .with_precedence(raw.precedence)
            .with_approximation(raw.approximation))
    }

    /// # Safety
    /// The caller supplies the arrays that the header counts, and what their
    /// colours name.
    unsafe fn layer_header(
        &self,
        raw: &EmuellaJ2kJpxLayerHeaderV0,
    ) -> Result<JpxLayerHeader<'call>, AbiFailure> {
        let mut header = JpxLayerHeader::default();
        // SAFETY: The caller supplies the colours that the header counts.
        let colors = unsafe { self.list(raw.colors, raw.color_count, "colors") }?;
        let colors = colors
            .iter()
            // SAFETY: The caller supplies what each colour names.
            .map(|source| unsafe { self.color(source) });
        header.color_specifications = some(colors.collect::<Result<_, _>>()?);
        // SAFETY: The caller supplies the definitions that the header counts.
        let definitions = unsafe {
            self.list(
                raw.channel_definitions,
                raw.channel_definition_count,
                "channel definitions",
            )
        }?;
        let definitions = definitions
            .iter()
            .map(|one| JpxChannelDefinition::new(one.channel, one.kind, one.association));
        header.channel_definitions = some(definitions.collect());
        // SAFETY: The caller supplies the codestreams that the header counts.
        let registration =
            unsafe { self.list(raw.registration, raw.registration_count, "registration") }?;
        let points = (raw.grid_x, raw.grid_y);
        header.registration = some(registration.iter().map(registered).collect())
            .map(|codestreams| JpxRegistration::new(points, codestreams));
        unused(
            header.registration.is_some() || points == (0, 0),
            "registration",
        )?;
        // SAFETY: The caller supplies the formats that the header counts.
        let formats =
            unsafe { self.list(raw.pixel_formats, raw.pixel_format_count, "pixel formats") }?;
        header.pixel_formats = some(formats.iter().map(pixel_format).collect::<Result<_, _>>()?);
        // SAFETY: The caller supplies the bytes of the transparent colour.
        let key = unsafe { self.bytes(raw.chroma_key, raw.chroma_key_bytes, "chroma key") }?;
        header.opacity = match raw.opacity {
            EMUELLA_J2K_JPX_OPACITY_NONE => None,
            EMUELLA_J2K_JPX_OPACITY_LAST_CHANNEL => Some(JpxOpacity::LastChannel),
            EMUELLA_J2K_JPX_OPACITY_PREMULTIPLIED_LAST_CHANNEL => {
                Some(JpxOpacity::PremultipliedLastChannel)
            }
            EMUELLA_J2K_JPX_OPACITY_CHROMA_KEY => Some(JpxOpacity::ChromaKey {
                channels: raw.chroma_key_channels,
                values: key.into(),
            }),
            _ => return Err(unknown("opacity")),
        };
        let zero = raw.opacity == EMUELLA_J2K_JPX_OPACITY_CHROMA_KEY
            || (raw.chroma_key_channels == 0 && key.is_empty());
        unused(zero, "chroma key")?;
        let capture = grid(raw.has_capture_resolution, &raw.capture_resolution)?;
        let default_display = grid(
            raw.has_default_display_resolution,
            &raw.default_display_resolution,
        )?;
        if capture.is_some() || default_display.is_some() {
            header.resolution = Some(JpxResolution {
                capture,
                default_display,
            });
        }
        Ok(header)
    }

    /// # Safety
    /// The caller supplies the headers, as [`Self::structures`] asks, and what
    /// they name.
    unsafe fn layer_headers(
        &self,
        pointer: *const EmuellaJ2kJpxLayerHeaderV0,
        count: usize,
    ) -> Result<Vec<JpxLayerHeader<'call>>, AbiFailure> {
        // SAFETY: The caller supplies the headers that it counts.
        let headers = unsafe { self.structures(pointer, count) }?;
        headers
            .iter()
            // SAFETY: The caller supplies what each header names.
            .map(|raw| unsafe { self.layer_header(raw) })
            .collect()
    }

    /// # Safety
    /// The caller supplies the sets, and the instructions that each counts.
    unsafe fn instruction_sets(
        &self,
        pointer: *const EmuellaJ2kJpxInstructionSetSourceV0,
        count: usize,
    ) -> Result<Vec<JpxInstructionSet<'call>>, AbiFailure> {
        // SAFETY: The caller supplies the sets that it counts.
        let sources = unsafe { self.list(pointer, count, "instruction sets") }?;
        let mut sets = Vec::with_capacity(sources.len());
        for source in sources {
            // SAFETY: The caller supplies the structure of the set.
            let raw = unsafe { versioned(source.set) }?;
            require(raw.reserved_message_bytes == 0, || {
                "an instruction set that the standard reserves cannot be written".into()
            })?;
            // SAFETY: The caller supplies the instructions that the set counts.
            let given = unsafe { self.structures(source.instructions, raw.instruction_count) }?;
            let instructions = given
                .iter()
                .map(instruction)
                .collect::<Result<Vec<_>, _>>()?;
            let set = JpxInstructionSet::new(&instructions).ok_or_else(|| {
                AbiFailure::invalid(
                    "an instruction set has an instruction at least; all or none have a size, \
                     and all or none a crop, none of them empty; a life is below 2^31 - 1 and a \
                     next use below 2^31; and there are at most 3 quarter turns",
                )
            })?;
            sets.push(
                set.with_repeats(repeats(raw.repeats, raw.repeats_forever)?)
                    .with_tick(raw.tick),
            );
        }
        Ok(sets)
    }

    /// # Safety
    /// The caller supplies the arrays that the extension counts, and what is in
    /// them.
    unsafe fn extension(
        &self,
        raw: &EmuellaJ2kJpxExtensionSourceV0,
    ) -> Result<JpxLayerExtension<'call>, AbiFailure> {
        // SAFETY: The caller supplies the headers that the extension counts.
        let headers = unsafe {
            self.codestream_headers(raw.codestream_headers, raw.codestream_header_count)
        }?;
        // SAFETY: The caller supplies the groups that the extension counts.
        let sources = unsafe { self.list(raw.groups, raw.group_count, "extension groups") }?;
        let mut groups = Vec::with_capacity(sources.len());
        let mut threads = false;
        for source in sources {
            // SAFETY: The caller supplies the headers that the group counts.
            let layers =
                unsafe { self.layer_headers(source.layer_headers, source.layer_header_count) }?;
            // SAFETY: The caller supplies the instruction sets that the group counts.
            let sets = unsafe {
                self.instruction_sets(source.instruction_sets, source.instruction_set_count)
            }?;
            threads |= !sets.is_empty();
            groups.push((layers, sets));
        }
        let frames = flag(raw.has_frames, "has_frames")?.then_some(raw.frames);
        unused(frames.is_some() || raw.frames == 0, "extension")?;
        unused(threads || (raw.start == 0 && frames.is_none()), "extension")?;
        let extension = JpxLayerExtension::new(raw.repetitions, headers, groups);
        Ok(match threads {
            true => extension.with_timing(raw.start, frames),
            false => extension,
        })
    }

    /// # Safety
    /// The caller supplies the box, its data and its entities.
    unsafe fn metadata(
        &self,
        source: &EmuellaJ2kJpxMetadataSourceV0,
    ) -> Result<JpxMetadataBox<'call>, AbiFailure> {
        // SAFETY: The caller supplies the structure.
        let raw = unsafe { versioned(source.metadata) }?;
        // SAFETY: The caller supplies the bytes that the structure counts.
        let data = unsafe { self.bytes(source.data, raw.data_bytes, "metadata data") }?;
        // SAFETY: The caller supplies the entities that the structure counts.
        let entities =
            unsafe { self.list(source.entities, raw.entity_count, "metadata entities") }?;
        let contents = match raw.contents {
            EMUELLA_J2K_JPX_METADATA_ASSOCIATION => JpxMetadata::Association,
            EMUELLA_J2K_JPX_METADATA_GROUP => JpxMetadata::Group,
            EMUELLA_J2K_JPX_METADATA_NUMBER_LIST => {
                JpxMetadata::NumberList(entities.iter().map(entity).collect::<Result<_, _>>()?)
            }
            EMUELLA_J2K_JPX_METADATA_LABEL => {
                let text = std::str::from_utf8(data)
                    .map_err(|_| AbiFailure::invalid("a label must be UTF-8"))?;
                JpxMetadata::Label(text.into())
            }
            EMUELLA_J2K_JPX_METADATA_IDENTIFIED => JpxMetadata::Identified {
                id: raw.id,
                data: data.into(),
            },
            EMUELLA_J2K_JPX_METADATA_CONTENTS => JpxMetadata::Contents(data.into()),
            _ => return Err(unknown("metadata contents")),
        };
        let (has_data, has_entities, has_id) = match contents {
            JpxMetadata::NumberList(_) => (false, true, false),
            JpxMetadata::Identified { .. } => (true, false, true),
            JpxMetadata::Label(_) | JpxMetadata::Contents(_) => (true, false, false),
            _ => (false, false, false),
        };
        let zero = (has_data || data.is_empty())
            && (has_entities || entities.is_empty())
            && (has_id || raw.id == [0; 16]);
        unused(zero, "metadata")?;
        let one = JpxMetadataBox::new(place(&raw)?, raw.box_type, contents);
        if flag(raw.has_parent, "has_parent")? {
            return Ok(one.with_parent(raw.parent));
        }
        unused(raw.parent == 0, "metadata")?;
        Ok(one)
    }

    /// # Safety
    /// The caller supplies the contents and everything that they name.
    unsafe fn contents(
        &self,
        pointer: *const EmuellaJ2kJpxContentsV0,
    ) -> Result<JpxContents<'call>, AbiFailure> {
        // SAFETY: The caller supplies the structure.
        let raw = unsafe { versioned(pointer) }?;
        let mut contents = JpxContents::default();
        contents.baseline = flag(raw.baseline, "baseline")?;
        // SAFETY: The caller supplies the codestreams that the contents count.
        let sources = unsafe { self.list(raw.codestreams, raw.codestream_count, "codestreams") }?;
        let sources = sources
            .iter()
            // SAFETY: The caller supplies what each codestream names.
            .map(|source| unsafe { self.codestream(source) });
        contents.codestreams = sources.collect::<Result<_, _>>()?;
        // SAFETY: The caller supplies the groups that the contents count, and what is in them.
        let given = unsafe {
            self.list(
                raw.codestream_groups,
                raw.codestream_group_count,
                "codestream groups",
            )
        }?;
        let mut items = Vec::with_capacity(given.len());
        for item in given {
            require(item.reserved_bytes == [0; 7], || {
                "codestream group reserved fields must be zero".into()
            })?;
            let parent = flag(item.has_parent, "has_parent")?.then_some(item.parent);
            unused(parent.is_some() || item.parent == 0, "codestream group")?;
            let source = if item.codestream.is_null() {
                None
            } else {
                // SAFETY: The caller supplies the codestream of a non-null pointer.
                let source = unsafe { self.list(item.codestream, 1, "codestream group") }?;
                // SAFETY: The caller supplies what the codestream names.
                Some(unsafe { self.codestream(&source[0]) }?)
            };
            items.push((source, parent));
        }
        contents.codestream_groups = codestream_groups(items)?;
        // SAFETY: The caller supplies the pieces that the contents count.
        let order = unsafe { self.list(raw.piece_order, raw.piece_order_count, "piece order") }?;
        contents.piece_order = order
            .iter()
            .map(|one| (one.codestream, one.piece))
            .collect();
        if !raw.default_codestream_header.is_null() {
            // SAFETY: The caller supplies the header of a non-null pointer.
            let headers = unsafe { self.codestream_headers(raw.default_codestream_header, 1) }?;
            contents.default_codestream_header = headers.into_iter().next().unwrap_or_default();
        }
        if !raw.default_layer_header.is_null() {
            // SAFETY: The caller supplies the header of a non-null pointer.
            let headers = unsafe { self.layer_headers(raw.default_layer_header, 1) }?;
            contents.default_layer_header = headers.into_iter().next().unwrap_or_default();
        }
        // SAFETY: The caller supplies the headers that the contents count.
        contents.codestream_headers = unsafe {
            self.codestream_headers(raw.codestream_headers, raw.codestream_header_count)
        }?;
        // SAFETY: The caller supplies the headers that the contents count.
        contents.layer_headers =
            unsafe { self.layer_headers(raw.layer_headers, raw.layer_header_count) }?;
        // SAFETY: The caller supplies the composition of a non-null pointer.
        if let Some(raw) = unsafe { optional(raw.composition) }? {
            // SAFETY: The caller supplies the instruction sets that the composition counts.
            let sets =
                unsafe { self.instruction_sets(raw.instruction_sets, raw.instruction_set_count) }?;
            contents.composition = Some(
                JpxComposition::new(raw.width, raw.height, sets)
                    .with_repeats(repeats(raw.repeats, raw.repeats_forever)?),
            );
        }
        // SAFETY: The caller supplies the extensions that the contents count.
        let extensions = unsafe { self.structures(raw.extensions, raw.extension_count) }?;
        let extensions = extensions
            .iter()
            // SAFETY: The caller supplies what each extension names.
            .map(|raw| unsafe { self.extension(raw) });
        contents.extensions = extensions.collect::<Result<_, _>>()?;
        // SAFETY: The caller supplies the metadata boxes that the contents count.
        let metadata = unsafe { self.list(raw.metadata, raw.metadata_count, "metadata") }?;
        let metadata = metadata
            .iter()
            // SAFETY: The caller supplies what each box names.
            .map(|source| unsafe { self.metadata(source) });
        contents.metadata = metadata.collect::<Result<_, _>>()?;
        // SAFETY: The caller supplies the features that the contents count.
        let stated = unsafe {
            self.list(
                raw.stated_features,
                raw.stated_feature_count,
                "stated features",
            )
        }?;
        contents.stated_features = stated.to_vec();
        // SAFETY: The caller supplies the features that the contents count.
        let vendor = unsafe {
            self.list(
                raw.vendor_features,
                raw.vendor_feature_count,
                "vendor features",
            )
        }?;
        let vendor = vendor.iter().map(|one| {
            require(one.reserved_bytes == [0; 7], || {
                "vendor feature reserved fields must be zero".into()
            })?;
            let display = flag(one.display, "display")?;
            Ok(JpxVendorFeature::new(one.id, display))
        });
        contents.vendor_features = vendor.collect::<Result<_, AbiFailure>>()?;
        Ok(contents)
    }
}

#[unsafe(no_mangle)]
/// Write a JPX file of what `contents` describe.
///
/// The codestreams are written as they are, from this library's encoder or from
/// anywhere else, Part 2 included. The library makes their headers and the
/// list of what a reader needs, checks the whole against the rules of the
/// standard, and reads the file back before it returns it. `output` is null
/// unless the whole file is there: `emuella_j2k_encoded_size`,
/// `emuella_j2k_encoded_copy` and `emuella_j2k_encoded_write` give its bytes.
///
/// The structures that reading fills in, for a colour, an instruction and its
/// set, an entity and a metadata box, are taken as they are, but for what a
/// file cannot have written, such as `EMUELLA_J2K_JPX_OTHER`. An unknown value,
/// a value beside a choice that leaves it unused, more entries than
/// `EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES` and a description that contradicts itself
/// are `INVALID_ARGUMENT`; one that breaks a rule of the standard or contradicts
/// a codestream is that or `INVALID_INPUT`. The file is as large as all that is
/// named, each time that it is.
///
/// # Safety
/// `contents` and every structure, array and string of bytes that it names, and
/// that those name, must be readable and initialised in the counts and sizes
/// that are stated, and unwritten during the call. `output` must provide
/// writable storage for one handle and a non-null `error_output` for one error
/// pointer, disjoint from each other and from the rest. The library keeps none
/// of these pointers. The handle belongs to the caller and must be released
/// exactly once with `emuella_j2k_encoded_destroy`.
pub unsafe extern "C" fn emuella_j2k_jpx_write(
    contents: *const EmuellaJ2kJpxContentsV0,
    output: *mut *mut EmuellaJ2kEncoded,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        let call = ForeignCall;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "encoded_output") }?;
        let description = Description {
            call: &call,
            entries_left: Cell::new(EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES),
        };
        // SAFETY: The export supplies the description and what it names.
        let contents = unsafe { description.contents(contents) }?;
        let encoded = Box::new(EncodedState {
            bytes: write_jpx(&contents)?,
        });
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

#[cfg(test)]
pub(crate) mod tests;
