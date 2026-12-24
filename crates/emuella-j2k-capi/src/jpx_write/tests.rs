//! What C describes is written as the facade writes the same description, and
//! what it cannot mean is refused.

use super::*;
use crate::jpx::tests::{INVALID, call, open, refused};
use crate::tests::{expected_refusal, grey_icc_profile, jpx_contents};
use std::any::Any;
use std::cell::RefCell;
use std::sync::atomic::{AtomicPtr, Ordering};

const NEW: EmuellaJ2kSampleFormatV0 = EmuellaJ2kSampleFormatV0 {
    bits_per_sample: 0,
    is_signed: 0,
};

/// The arrays that a description names, for as long as it is used.
#[derive(Default)]
struct Kept(RefCell<Vec<Box<dyn Any>>>);

impl Kept {
    /// An array that can be changed through what it is named by, or null.
    fn list<T: 'static>(&self, items: Vec<T>) -> *const T {
        if items.is_empty() {
            return ptr::null();
        }
        let mut items = Box::new(items);
        let pointer = items.as_mut_ptr();
        self.0.borrow_mut().push(items);
        pointer
    }

    fn one<T: 'static>(&self, item: T) -> *const T {
        self.list(vec![item])
    }

    fn source(&self, source: &JpxCodestreamSource<'_>) -> EmuellaJ2kJpxCodestreamSourceV0 {
        EmuellaJ2kJpxCodestreamSourceV0 {
            data: self.list(source.bytes.to_vec()),
            data_bytes: source.bytes.len(),
            pieces: self.list(source.pieces.clone()),
            piece_count: source.pieces.len(),
        }
    }

    fn groups(
        &self,
        group: &JpxCodestreamGroup<'_>,
        parent: Option<usize>,
        items: &mut Vec<EmuellaJ2kJpxCodestreamItemV0>,
    ) {
        let item = |codestream, parent: Option<usize>| EmuellaJ2kJpxCodestreamItemV0 {
            codestream,
            parent: parent.unwrap_or(0),
            has_parent: parent.is_some().into(),
            reserved_bytes: [0; 7],
        };
        let own = items.len();
        items.push(item(ptr::null(), parent));
        for one in &group.items {
            match one {
                JpxCodestreamItem::Codestream(source) => {
                    items.push(item(self.one(self.source(source)), Some(own)));
                }
                JpxCodestreamItem::Group(group) => self.groups(group, Some(own), items),
                _ => unreachable!(),
            }
        }
    }

    fn codestream_header(
        &self,
        header: &JpxCodestreamHeader<'_>,
    ) -> EmuellaJ2kJpxCodestreamHeaderV0 {
        let format = |one: &JpxSampleFormat| EmuellaJ2kSampleFormatV0 {
            bits_per_sample: one.bits_per_sample,
            is_signed: one.signed.into(),
        };
        let formats = |list: &[JpxSampleFormat]| list.iter().map(format).collect::<Vec<_>>();
        let components = formats(header.component_formats.as_deref().unwrap_or_default());
        let mapping = header.component_mapping.iter().flatten();
        let mapping: Vec<_> = mapping
            .map(|one| match *one {
                JpxChannelSource::Component(component) => EmuellaJ2kFileChannelSourceV0 {
                    component,
                    column: 0,
                    kind: EMUELLA_J2K_CHANNEL_SOURCE_COMPONENT,
                    reserved_byte: 0,
                },
                JpxChannelSource::Palette { component, column } => EmuellaJ2kFileChannelSourceV0 {
                    component,
                    column: column.into(),
                    kind: EMUELLA_J2K_CHANNEL_SOURCE_PALETTE,
                    reserved_byte: 0,
                },
                _ => unreachable!(),
            })
            .collect();
        let palette = header.palette.as_ref();
        let columns = palette.map_or(vec![], |one| formats(&one.columns));
        let values = palette.map_or(vec![], |one| one.values.to_vec());
        let image = header.image.as_ref();
        EmuellaJ2kJpxCodestreamHeaderV0 {
            struct_size: size_of::<EmuellaJ2kJpxCodestreamHeaderV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            component_format_count: components.len(),
            component_formats: self.list(components),
            palette_column_count: columns.len(),
            palette_columns: self.list(columns),
            palette_bytes: values.len(),
            palette_values: self.list(values),
            component_mapping_count: mapping.len(),
            component_mapping: self.list(mapping),
            width: image.map_or(0, |one| one.width),
            height: image.map_or(0, |one| one.height),
            component_count: image.map_or(0, |one| one.components),
            palette_entry_count: palette.map_or(0, |one| one.entries),
            sample_format: image
                .and_then(|one| one.sample_format)
                .map_or(NEW, |one| format(&one)),
            unknown_color_space: image.is_some_and(|one| one.unknown_color_space).into(),
            intellectual_property: image.is_some_and(|one| one.intellectual_property).into(),
            has_image_header: image.is_some().into(),
            reserved_byte: 0,
        }
    }

    fn color(&self, color: &JpxColorSpecification<'_>) -> EmuellaJ2kJpxColorSourceV0 {
        let mut raw = output_structure!(EmuellaJ2kJpxColorV0 {
            precedence: color.precedence,
            approximation: color.approximation,
        });
        let mut data = vec![];
        match &color.method {
            JpxColorMethod::Enumerated { space, parameters } => {
                raw.method = EMUELLA_J2K_JPX_COLOR_ENUMERATED;
                raw.space = *space;
                data = parameters.to_vec();
            }
            JpxColorMethod::RestrictedIcc(profile) => {
                raw.method = EMUELLA_J2K_JPX_COLOR_RESTRICTED_ICC;
                data = profile.to_vec();
            }
            JpxColorMethod::AnyIcc(profile) => {
                raw.method = EMUELLA_J2K_JPX_COLOR_ANY_ICC;
                data = profile.to_vec();
            }
            JpxColorMethod::Vendor { id, parameters } => {
                raw.method = EMUELLA_J2K_JPX_COLOR_VENDOR;
                raw.vendor_id = *id;
                data = parameters.to_vec();
            }
            JpxColorMethod::Parameterized {
                primaries,
                transfer,
                matrix,
                full_range,
            } => {
                raw.method = EMUELLA_J2K_JPX_COLOR_PARAMETERIZED;
                (raw.primaries, raw.transfer, raw.matrix) = (*primaries, *transfer, *matrix);
                raw.full_range = (*full_range).into();
            }
            _ => unreachable!(),
        }
        raw.data_bytes = data.len();
        EmuellaJ2kJpxColorSourceV0 {
            color: self.one(raw),
            data: self.list(data),
        }
    }

    fn layer_header(&self, header: &JpxLayerHeader<'_>) -> EmuellaJ2kJpxLayerHeaderV0 {
        let colors = header.color_specifications.iter().flatten();
        let colors: Vec<_> = colors.map(|one| self.color(one)).collect();
        let definitions = header.channel_definitions.iter().flatten();
        let definitions: Vec<_> = definitions
            .map(|one| EmuellaJ2kFileChannelDefinitionV0 {
                channel: one.channel,
                kind: one.kind,
                association: one.association,
            })
            .collect();
        let registration = header.registration.as_ref();
        let codestreams = registration.iter().flat_map(|one| &one.codestreams);
        let codestreams: Vec<_> = codestreams
            .map(|one| EmuellaJ2kJpxRegistrationV0 {
                codestream: one.codestream,
                resolution_x: one.resolution.0,
                resolution_y: one.resolution.1,
                offset_x: one.offset.0,
                offset_y: one.offset.1,
            })
            .collect();
        let formats = header.pixel_formats.iter().flatten();
        let formats: Vec<_> = formats
            .map(|one| {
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
                    _ => unreachable!(),
                };
                EmuellaJ2kJpxPixelFormatV0 {
                    channel: one.channel,
                    bits,
                    format,
                    reserved_byte: 0,
                }
            })
            .collect();
        let (opacity, channels, key) = match &header.opacity {
            None => (EMUELLA_J2K_JPX_OPACITY_NONE, 0, vec![]),
            Some(JpxOpacity::LastChannel) => (EMUELLA_J2K_JPX_OPACITY_LAST_CHANNEL, 0, vec![]),
            Some(JpxOpacity::PremultipliedLastChannel) => (
                EMUELLA_J2K_JPX_OPACITY_PREMULTIPLIED_LAST_CHANNEL,
                0,
                vec![],
            ),
            Some(JpxOpacity::ChromaKey { channels, values }) => (
                EMUELLA_J2K_JPX_OPACITY_CHROMA_KEY,
                *channels,
                values.to_vec(),
            ),
            _ => unreachable!(),
        };
        let grid = |one: Option<&JpxGridResolution>| {
            one.map_or_else(Default::default, |one| EmuellaJ2kGridResolutionV0 {
                vertical_numerator: one.vertical_numerator,
                vertical_denominator: one.vertical_denominator,
                horizontal_numerator: one.horizontal_numerator,
                horizontal_denominator: one.horizontal_denominator,
                vertical_exponent: one.vertical_exponent,
                horizontal_exponent: one.horizontal_exponent,
                reserved_bytes: [0; 6],
            })
        };
        let resolution = header.resolution.as_ref();
        let capture = resolution.and_then(|one| one.capture.as_ref());
        let display = resolution.and_then(|one| one.default_display.as_ref());
        EmuellaJ2kJpxLayerHeaderV0 {
            struct_size: size_of::<EmuellaJ2kJpxLayerHeaderV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            color_count: colors.len(),
            colors: self.list(colors),
            channel_definition_count: definitions.len(),
            channel_definitions: self.list(definitions),
            registration_count: codestreams.len(),
            registration: self.list(codestreams),
            pixel_format_count: formats.len(),
            pixel_formats: self.list(formats),
            chroma_key_bytes: key.len(),
            chroma_key: self.list(key),
            capture_resolution: grid(capture),
            default_display_resolution: grid(display),
            grid_x: registration.map_or(0, |one| one.grid.0),
            grid_y: registration.map_or(0, |one| one.grid.1),
            opacity,
            chroma_key_channels: channels,
            has_capture_resolution: capture.is_some().into(),
            has_default_display_resolution: display.is_some().into(),
        }
    }

    fn set(&self, set: &JpxInstructionSet<'_>) -> EmuellaJ2kJpxInstructionSetSourceV0 {
        let instructions: Vec<_> = set
            .instructions()
            .map(|one| {
                let (size, crop) = (one.size.unwrap_or_default(), one.crop);
                let crop_of = |of: fn(&JpxCrop) -> u32| crop.as_ref().map_or(0, of);
                output_structure!(EmuellaJ2kJpxInstructionV0 {
                    x: one.offset.0,
                    y: one.offset.1,
                    width: size.0,
                    height: size.1,
                    crop_x: crop_of(|one| one.x),
                    crop_y: crop_of(|one| one.y),
                    crop_width: crop_of(|one| one.width),
                    crop_height: crop_of(|one| one.height),
                    life: one.life.unwrap_or(0),
                    next_use: one.next_use,
                    has_size: one.size.is_some().into(),
                    has_crop: crop.is_some().into(),
                    persists: one.persist.into(),
                    waits: one.life.is_none().into(),
                    quarter_turns: one.rotation.quarter_turns,
                    flipped: one.rotation.flipped.into(),
                })
            })
            .collect();
        EmuellaJ2kJpxInstructionSetSourceV0 {
            set: self.one(output_structure!(EmuellaJ2kJpxInstructionSetV0 {
                instruction_count: instructions.len(),
                tick: set.tick,
                repeats: set.repeats.unwrap_or(0),
                repeats_forever: set.repeats.is_none().into(),
            })),
            instructions: self.list(instructions),
        }
    }

    fn sets(&self, sets: &[JpxInstructionSet<'_>]) -> *const EmuellaJ2kJpxInstructionSetSourceV0 {
        self.list(sets.iter().map(|one| self.set(one)).collect())
    }

    fn headers(
        &self,
        headers: &[JpxCodestreamHeader<'_>],
    ) -> *const EmuellaJ2kJpxCodestreamHeaderV0 {
        let headers = headers.iter().map(|one| self.codestream_header(one));
        self.list(headers.collect())
    }

    fn layers(&self, headers: &[JpxLayerHeader<'_>]) -> *const EmuellaJ2kJpxLayerHeaderV0 {
        self.list(headers.iter().map(|one| self.layer_header(one)).collect())
    }

    fn metadata(&self, one: &JpxMetadataBox<'_>) -> EmuellaJ2kJpxMetadataSourceV0 {
        use EMUELLA_J2K_JPX_PLACE_EXTENSION_CODESTREAM_HEADER as EXTENSION_CODESTREAM;
        use EMUELLA_J2K_JPX_PLACE_EXTENSION_LAYER_HEADER as EXTENSION_LAYER;
        use JpxMetadataPlace as Place;
        let (place, place_index, place_header) = match one.place {
            Place::File => (EMUELLA_J2K_JPX_PLACE_FILE, 0, 0),
            Place::Jp2Header => (EMUELLA_J2K_JPX_PLACE_JP2_HEADER, 0, 0),
            Place::CodestreamHeader(index) => (EMUELLA_J2K_JPX_PLACE_CODESTREAM_HEADER, index, 0),
            Place::LayerHeader(index) => (EMUELLA_J2K_JPX_PLACE_LAYER_HEADER, index, 0),
            Place::LayerExtension(index) => (EMUELLA_J2K_JPX_PLACE_LAYER_EXTENSION, index, 0),
            Place::ExtensionCodestreamHeader { extension, header } => {
                (EXTENSION_CODESTREAM, extension, header)
            }
            Place::ExtensionLayerHeader { extension, header } => {
                (EXTENSION_LAYER, extension, header)
            }
            _ => unreachable!(),
        };
        let (mut id, mut data, mut entities) = ([0; 16], vec![], vec![]);
        let contents = match &one.contents {
            JpxMetadata::Association => EMUELLA_J2K_JPX_METADATA_ASSOCIATION,
            JpxMetadata::Group => EMUELLA_J2K_JPX_METADATA_GROUP,
            JpxMetadata::NumberList(list) => {
                let list = list.iter().map(|one| {
                    let (kind, number) = match *one {
                        JpxEntity::RenderedResult => (EMUELLA_J2K_JPX_ENTITY_RENDERED_RESULT, 0),
                        JpxEntity::Codestream(number) => {
                            (EMUELLA_J2K_JPX_ENTITY_CODESTREAM, number)
                        }
                        JpxEntity::Layer(number) => (EMUELLA_J2K_JPX_ENTITY_LAYER, number),
                        _ => unreachable!(),
                    };
                    EmuellaJ2kJpxEntityV0 {
                        number,
                        kind,
                        reserved_bytes: [0; 3],
                    }
                });
                entities = list.collect();
                EMUELLA_J2K_JPX_METADATA_NUMBER_LIST
            }
            JpxMetadata::Label(text) => {
                data = text.as_bytes().to_vec();
                EMUELLA_J2K_JPX_METADATA_LABEL
            }
            JpxMetadata::Identified {
                id: own,
                data: with,
            } => {
                (id, data) = (*own, with.to_vec());
                EMUELLA_J2K_JPX_METADATA_IDENTIFIED
            }
            JpxMetadata::Contents(contents) => {
                data = contents.to_vec();
                EMUELLA_J2K_JPX_METADATA_CONTENTS
            }
            _ => unreachable!(),
        };
        EmuellaJ2kJpxMetadataSourceV0 {
            metadata: self.one(output_structure!(EmuellaJ2kJpxMetadataV0 {
                data_bytes: data.len(),
                entity_count: entities.len(),
                parent: one.parent.unwrap_or(0),
                place_index,
                place_header,
                id,
                box_type: one.box_type,
                contents,
                place,
                has_parent: one.parent.is_some().into(),
            })),
            data: self.list(data),
            entities: self.list(entities),
        }
    }

    fn extension(&self, one: &JpxLayerExtension<'_>) -> EmuellaJ2kJpxExtensionSourceV0 {
        let groups = one.groups.iter();
        let mut layers = &one.layer_headers[..];
        let groups: Vec<_> = groups
            .map(|group| {
                let (own, rest) = layers.split_at(group.layer_headers.len());
                layers = rest;
                EmuellaJ2kJpxGroupSourceV0 {
                    layer_headers: self.layers(own),
                    layer_header_count: own.len(),
                    instruction_sets: self.sets(&group.instruction_sets),
                    instruction_set_count: group.instruction_sets.len(),
                }
            })
            .collect();
        EmuellaJ2kJpxExtensionSourceV0 {
            struct_size: size_of::<EmuellaJ2kJpxExtensionSourceV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            codestream_headers: self.headers(&one.codestream_headers),
            codestream_header_count: one.codestream_headers.len(),
            group_count: groups.len(),
            groups: self.list(groups),
            repetitions: one.repetitions,
            frames: one.frames.unwrap_or(0),
            start: one.start.unwrap_or(0),
            has_frames: one.frames.is_some().into(),
            reserved_bytes: [0; 3],
        }
    }

    /// The description of the facade as C gives it.
    fn contents(&self, contents: &JpxContents<'_>) -> EmuellaJ2kJpxContentsV0 {
        let sources = contents.codestreams.iter().map(|one| self.source(one));
        let mut items = vec![];
        for group in &contents.codestream_groups {
            self.groups(group, None, &mut items);
        }
        let order = contents.piece_order.iter();
        let order = order.map(|&(codestream, piece)| EmuellaJ2kJpxPieceV0 { codestream, piece });
        let composition = contents.composition.as_ref().map_or(ptr::null(), |one| {
            self.one(EmuellaJ2kJpxCompositionV0 {
                struct_size: size_of::<EmuellaJ2kJpxCompositionV0>(),
                abi_version: EMUELLA_J2K_ABI_VERSION,
                reserved: 0,
                instruction_sets: self.sets(&one.instruction_sets),
                instruction_set_count: one.instruction_sets.len(),
                width: one.width,
                height: one.height,
                repeats: one.repeats.unwrap_or(0),
                repeats_forever: one.repeats.is_none().into(),
                reserved_bytes: [0; 6],
            })
        });
        let extensions = contents.extensions.iter().map(|one| self.extension(one));
        let metadata = contents.metadata.iter().map(|one| self.metadata(one));
        let vendor = contents.vendor_features.iter();
        let vendor = vendor.map(|one| EmuellaJ2kJpxVendorFeatureV0 {
            id: one.id,
            display: one.display.into(),
            reserved_bytes: [0; 7],
        });
        EmuellaJ2kJpxContentsV0 {
            struct_size: size_of::<EmuellaJ2kJpxContentsV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            codestreams: self.list(sources.collect()),
            codestream_count: contents.codestreams.len(),
            codestream_group_count: items.len(),
            codestream_groups: self.list(items),
            piece_order: self.list(order.collect()),
            piece_order_count: contents.piece_order.len(),
            default_codestream_header: self
                .one(self.codestream_header(&contents.default_codestream_header)),
            default_layer_header: self.one(self.layer_header(&contents.default_layer_header)),
            codestream_headers: self.headers(&contents.codestream_headers),
            codestream_header_count: contents.codestream_headers.len(),
            layer_headers: self.layers(&contents.layer_headers),
            layer_header_count: contents.layer_headers.len(),
            composition,
            extensions: self.list(extensions.collect()),
            extension_count: contents.extensions.len(),
            metadata: self.list(metadata.collect()),
            metadata_count: contents.metadata.len(),
            stated_features: self.list(contents.stated_features.clone()),
            stated_feature_count: contents.stated_features.len(),
            vendor_features: self.list(vendor.collect()),
            vendor_feature_count: contents.vendor_features.len(),
            baseline: contents.baseline.into(),
            reserved_bytes: [0; 7],
        }
    }
}

/// The file that `contents` describe, or its refusal.
///
/// # Safety
/// As [`emuella_j2k_jpx_write`].
unsafe fn write_raw(contents: *const EmuellaJ2kJpxContentsV0) -> Result<Vec<u8>, String> {
    let mut output = ptr::dangling_mut();
    // SAFETY: The caller supplies the description; the output is local storage.
    let written = call(|error| unsafe { emuella_j2k_jpx_write(contents, &mut output, error) });
    assert_eq!(written.is_ok(), !output.is_null());
    written.map_err(refused)?;
    // SAFETY: The handle is live, the buffer has the size that it gives, and it
    // is released once.
    unsafe {
        let mut size = 0;
        let ok = EMUELLA_J2K_STATUS_OK;
        assert_eq!(
            emuella_j2k_encoded_size(output, &mut size, ptr::null_mut()),
            ok
        );
        let mut bytes = vec![0; size];
        let error = ptr::null_mut();
        assert_eq!(
            emuella_j2k_encoded_copy(output, bytes.as_mut_ptr(), size, error),
            ok
        );
        emuella_j2k_encoded_destroy(output);
        Ok(bytes)
    }
}

fn written(contents: &JpxContents<'_>) -> Result<Vec<u8>, String> {
    let kept = Kept::default();
    let raw = kept.contents(contents);
    // SAFETY: The description and all that it names are kept for the call.
    unsafe { write_raw(&raw) }
}

fn invalid(message: &str) -> String {
    let [status, feature] = INVALID;
    format!("refused {status} {feature} {message}\n")
}

/// Codestreams that are in groups in groups, some of them in pieces.
fn grouped() -> JpxContents<'static> {
    let [_, (_, pieces), ..] = jpx_contents(&grey_icc_profile());
    let split = pieces.codestreams[0].clone();
    let whole = split.clone().with_pieces(vec![]);
    let group = JpxCodestreamGroup::new;
    let (item, within) = (JpxCodestreamItem::Codestream, JpxCodestreamItem::Group);
    let mut contents = pieces;
    let other = split.clone();
    contents.codestreams.push(whole.clone());
    contents.codestream_groups = vec![
        group(vec![
            within(group(vec![item(whole.clone()), item(whole.clone())])),
            within(group(vec![item(split), item(whole.clone())])),
        ]),
        group(vec![item(whole), item(other)]),
    ];
    contents.piece_order = vec![(4, 1), (0, 1), (0, 0), (4, 0), (7, 0), (7, 1)];
    let mut layer = JpxLayerHeader::default();
    layer.registration = Some(JpxRegistration::new(
        (1, 1),
        vec![JpxRegisteredCodestream::new(1, (1, 1), (0, 0))],
    ));
    contents.layer_headers = vec![layer];
    contents
}

/// The groups are in the order of the file, and what is in them too.
fn described(contents: &JpxContents<'_>, expected: &[u8]) {
    let info = open(expected).info;
    assert_eq!(info.departure_count, 0);
    let extended = contents.extensions.iter();
    let extended = extended.map(|one| one.repetitions as usize * one.layer_headers.len());
    let own = match contents.layer_headers.len() {
        0 => contents.codestreams.len(),
        count => count,
    };
    assert_eq!(info.layer_count, own + extended.sum::<usize>());
}

#[test]
fn every_description_is_written_as_the_facade_writes_it() {
    let shared = jpx_contents(&grey_icc_profile());
    let mut unlimited = shared[2].1.clone();
    let composition = unlimited.composition.take().unwrap();
    unlimited.composition = Some(composition.with_repeats(None));
    let mut unnamed = shared[4].1.clone();
    let mut key = JpxLayerHeader::default();
    key.opacity = Some(JpxOpacity::ChromaKey {
        channels: 3,
        values: vec![1, 2, 3].into(),
    });
    unnamed.layer_headers = vec![key];
    unnamed.baseline = false;
    let more = [
        ("grouped", grouped()),
        ("unlimited", unlimited),
        ("key", unnamed),
    ];
    for (name, contents) in shared.into_iter().chain(more) {
        let expected = write_jpx(&contents).unwrap();
        assert_eq!(written(&contents).as_ref(), Ok(&expected), "{name}");
        described(&contents, &expected);
    }
}

/// What the facade refuses has its message and no file.
#[test]
fn a_refusal_of_the_facade_is_the_same_here() {
    let [
        (_, layers),
        (_, pieces),
        (_, shown),
        (_, stages),
        (_, still),
    ] = jpx_contents(&grey_icc_profile());
    type Change = fn(&mut JpxContents<'_>);
    let cases: [(&JpxContents<'_>, Change); 14] = [
        (&still, |one| one.codestreams.clear()),
        (&still, |one| {
            let cut = one.codestreams[0].bytes[..40].to_vec();
            one.codestreams[0] = JpxCodestreamSource::new(cut);
        }),
        (&still, |one| {
            one.default_layer_header = JpxLayerHeader::default()
        }),
        (&still, |one| one.metadata[0].box_type = *b"jp2c"),
        (&still, |one| one.metadata[0].parent = Some(3)),
        (&still, |one| one.stated_features = vec![5]),
        (&stages, |one| {
            one.default_codestream_header = JpxCodestreamHeader::default();
        }),
        (&stages, |one| one.baseline = true),
        (&pieces, |one| one.codestreams[0].pieces[0] += 1),
        (&pieces, |one| one.piece_order = vec![(0, 1), (0, 1)]),
        (&layers, |one| {
            one.codestream_headers.pop();
        }),
        (&layers, |one| one.vendor_features.clear()),
        (&shown, |one| one.extensions[0].repetitions = 0),
        (&shown, |one| {
            one.extensions[1].codestream_headers.clear();
        }),
    ];
    for (index, (contents, change)) in cases.into_iter().enumerate() {
        let mut contents = contents.clone();
        change(&mut contents);
        let error = write_jpx(&contents).err();
        let Some(error) = error else {
            panic!("the facade writes case {index}");
        };
        let status = expected_refusal(&error);
        let written = written(&contents).unwrap_err();
        let expected = format!("refused {} {} {error}\n", status[0], status[1]);
        assert_eq!(written, expected, "{index}");
    }
}

type Raw = EmuellaJ2kJpxContentsV0;
/// A refusal, and the change to a description that has it.
type Refusal = (&'static str, fn(&mut Raw));

/// A structure that a description names.
///
/// # Safety
/// `pointer` is of an array of [`Kept`] with an entry of number `index`, and
/// nothing else refers to it.
unsafe fn at<'a, T>(pointer: *const T, index: usize) -> &'a mut T {
    // SAFETY: The array was kept from a mutable pointer, and the caller has the
    // only reference to it.
    unsafe { &mut *pointer.cast_mut().add(index) }
}

/// Change a list of the description, or a structure that it names.
macro_rules! within {
    ($raw:ident . $($field:ident [$index:literal]).+) => {{
        let pointer = &$raw;
        // SAFETY: The fixtures have these entries, one of which is changed.
        $(let pointer = unsafe { at(pointer.$field, $index) };)+
        pointer
    }};
}

#[track_caller]
fn refuses(contents: &JpxContents<'_>, cases: &[Refusal]) {
    for (message, change) in cases {
        let kept = Kept::default();
        let mut raw = kept.contents(contents);
        change(&mut raw);
        // SAFETY: What a description still names is kept, and what it does not
        // may name is refused before it is read.
        let written = unsafe { write_raw(&raw) }.map(|file| file.len());
        assert_eq!(written, Err(invalid(message)));
    }
}

const UNUSED: u8 = 1;

/// Fields that a reader fills in, and those of the lists, for what no file can
/// have.
#[test]
fn values_that_mean_nothing_are_refused() {
    let [
        (_, layers),
        (_, pieces),
        (_, shown),
        (_, stages),
        (_, still),
    ] = jpx_contents(&grey_icc_profile());
    let grouped = grouped();
    refuses(
        &still,
        &[
            (
                "contents: structure is smaller than the required version",
                |one| {
                    one.struct_size -= 1;
                },
            ),
            ("contents: structure ABI version is incompatible", |one| {
                one.abi_version += 1
            }),
            ("contents reserved fields must be zero", |one| {
                one.reserved = 1
            }),
            ("contents reserved fields must be zero", |one| {
                one.reserved_bytes[6] = 1
            }),
            ("baseline must be zero or one", |one| one.baseline = 2),
            ("metadata contents is not a known value", |one| {
                within!(one.metadata[0].metadata[0]).contents = EMUELLA_J2K_JPX_OTHER;
            }),
            ("metadata place is not a known value", |one| {
                within!(one.metadata[0].metadata[0]).place = EMUELLA_J2K_JPX_OTHER;
            }),
            ("metadata reserved fields must be zero", |one| {
                within!(one.metadata[0].metadata[0]).reserved_byte = 1;
            }),
            ("has_parent must be zero or one", |one| {
                within!(one.metadata[0].metadata[0]).has_parent = 2;
            }),
            (
                "metadata fields that nothing would use must be zero",
                |one| {
                    within!(one.metadata[0].metadata[0]).parent = 1;
                },
            ),
            (
                "metadata fields that nothing would use must be zero",
                |one| {
                    within!(one.metadata[0].metadata[0]).id[15] = UNUSED;
                },
            ),
            (
                "metadata fields that nothing would use must be zero",
                |one| {
                    within!(one.metadata[0].metadata[0]).contents =
                        EMUELLA_J2K_JPX_METADATA_ASSOCIATION;
                },
            ),
            (
                "metadata place fields that nothing would use must be zero",
                |one| {
                    within!(one.metadata[0].metadata[0]).place_index = 1;
                },
            ),
            (
                "metadata place fields that nothing would use must be zero",
                |one| {
                    within!(one.metadata[0].metadata[0]).place_header = 1;
                },
            ),
            ("a label must be UTF-8", |one| {
                within!(one.metadata[0].metadata[0]).contents = EMUELLA_J2K_JPX_METADATA_LABEL;
                *within!(one.metadata[0].data[2]) = 0xff;
            }),
        ],
    );
    refuses(
        &layers,
        &[
            ("codestream_header reserved fields must be zero", |one| {
                within!(one.codestream_headers[1]).reserved = 1;
            }),
            ("codestream_header reserved fields must be zero", |one| {
                within!(one.default_codestream_header[0]).reserved_byte = 1;
            }),
            ("has_image_header must be zero or one", |one| {
                within!(one.codestream_headers[0]).has_image_header = 2;
            }),
            ("unknown_color_space must be zero or one", |one| {
                within!(one.codestream_headers[0]).unknown_color_space = 2;
            }),
            ("intellectual_property must be zero or one", |one| {
                within!(one.codestream_headers[0]).intellectual_property = 2;
            }),
            (
                "codestream header fields that nothing would use must be zero",
                |one| {
                    within!(one.codestream_headers[0]).height = 4;
                },
            ),
            (
                "codestream header fields that nothing would use must be zero",
                |one| {
                    within!(one.codestream_headers[0]).unknown_color_space = 1;
                },
            ),
            (
                "codestream header fields that nothing would use must be zero",
                |one| {
                    within!(one.codestream_headers[0])
                        .sample_format
                        .bits_per_sample = 8;
                },
            ),
            ("is_signed must be zero or one", |one| {
                within!(one.codestream_headers[0].palette_columns[1]).is_signed = 2;
            }),
            (
                "palette fields that nothing would use must be zero",
                |one| {
                    within!(one.codestream_headers[0]).palette_column_count = 0;
                },
            ),
            (
                "palette fields that nothing would use must be zero",
                |one| {
                    within!(one.codestream_headers[2]).palette_entry_count = 1;
                },
            ),
            ("component mapping kind is not a known value", |one| {
                within!(one.codestream_headers[0].component_mapping[0]).kind = 9;
            }),
            ("component mapping reserved field must be zero", |one| {
                within!(one.codestream_headers[0].component_mapping[0]).reserved_byte = 1;
            }),
            (
                "component mapping fields that nothing would use must be zero",
                |one| {
                    within!(one.codestream_headers[0].component_mapping[1]).column = 1;
                },
            ),
            ("a palette column exceeds 255", |one| {
                within!(one.codestream_headers[0].component_mapping[2]).column = 256;
            }),
            ("layer_header reserved fields must be zero", |one| {
                within!(one.layer_headers[2]).reserved = 1;
            }),
            ("color reserved fields must be zero", |one| {
                within!(one.layer_headers[0].colors[0].color[0]).reserved_bytes[1] = 1;
            }),
            ("color method is not a known value", |one| {
                within!(one.layer_headers[0].colors[0].color[0]).method = EMUELLA_J2K_JPX_OTHER;
            }),
            ("full_range must be zero or one", |one| {
                within!(one.layer_headers[3].colors[0].color[0]).full_range = 2;
            }),
            ("color fields that nothing would use must be zero", |one| {
                within!(one.layer_headers[0].colors[0].color[0]).vendor_id[3] = UNUSED;
            }),
            ("color fields that nothing would use must be zero", |one| {
                within!(one.layer_headers[0].colors[0].color[0]).matrix = 1;
            }),
            ("color fields that nothing would use must be zero", |one| {
                within!(one.layer_headers[2].colors[1].color[0]).space = 17;
            }),
            ("color fields that nothing would use must be zero", |one| {
                within!(one.layer_headers[5].colors[0].color[0]).full_range = 1;
            }),
            ("color fields that nothing would use must be zero", |one| {
                within!(one.layer_headers[4].colors[0].color[0]).method =
                    EMUELLA_J2K_JPX_COLOR_PARAMETERIZED;
            }),
            (
                "registration fields that nothing would use must be zero",
                |one| {
                    within!(one.default_layer_header[0]).grid_y = 1;
                },
            ),
            ("pixel format is not a known value", |one| {
                within!(one.layer_headers[1].pixel_formats[0]).format = EMUELLA_J2K_JPX_OTHER;
            }),
            (
                "pixel format fields that nothing would use must be zero",
                |one| {
                    within!(one.layer_headers[1].pixel_formats[0]).bits = 3;
                },
            ),
            ("pixel format reserved field must be zero", |one| {
                within!(one.layer_headers[1].pixel_formats[1]).reserved_byte = 1;
            }),
            ("opacity is not a known value", |one| {
                within!(one.layer_headers[3]).opacity = EMUELLA_J2K_JPX_OTHER;
            }),
            (
                "chroma key fields that nothing would use must be zero",
                |one| {
                    within!(one.layer_headers[3]).chroma_key_channels = 1;
                },
            ),
            (
                "chroma key fields that nothing would use must be zero",
                |one| {
                    within!(one.layer_headers[2]).opacity = EMUELLA_J2K_JPX_OPACITY_NONE;
                },
            ),
            ("a resolution that is not written must be zero", |one| {
                within!(one.layer_headers[0]).has_capture_resolution = 0;
            }),
            ("resolution reserved fields must be zero", |one| {
                let header = within!(one.layer_headers[0]);
                header.default_display_resolution.reserved_bytes[5] = 1;
            }),
            (
                "has_capture_resolution and has_display_resolution must be zero or one",
                |one| within!(one.layer_headers[1]).has_default_display_resolution = 2,
            ),
            ("vendor feature reserved fields must be zero", |one| {
                within!(one.vendor_features[0]).reserved_bytes[0] = 1;
            }),
            ("display must be zero or one", |one| {
                within!(one.vendor_features[0]).display = 2;
            }),
        ],
    );
    refuses(
        &shown,
        &[
            ("composition reserved fields must be zero", |one| {
                within!(one.composition[0]).reserved_bytes[2] = 1;
            }),
            ("repeats_forever must be zero or one", |one| {
                within!(one.composition[0]).repeats_forever = 2;
            }),
            (
                "repeats fields that nothing would use must be zero",
                |one| {
                    within!(one.composition[0]).repeats_forever = 1;
                },
            ),
            ("instruction_set reserved fields must be zero", |one| {
                within!(one.composition[0].instruction_sets[0].set[0]).reserved_byte = 1;
            }),
            (
                "an instruction set that the standard reserves cannot be written",
                |one| {
                    within!(one.composition[0].instruction_sets[0].set[0]).reserved_message_bytes =
                        1;
                },
            ),
            (
                "an instruction set has an instruction at least; all or none have a size, and all \
                 or none a crop, none of them empty; a life is below 2^31 - 1 and a next use \
                 below 2^31; and there are at most 3 quarter turns",
                |one| {
                    within!(one.composition[0].instruction_sets[1].set[0]).instruction_count = 0;
                },
            ),
            ("instruction reserved fields must be zero", |one| {
                let set = within!(one.composition[0].instruction_sets[3]);
                within!(set.instructions[1]).reserved_byte = 1;
            }),
            (
                "an instruction that the standard reserves cannot be written",
                |one| {
                    within!(one.composition[0].instruction_sets[0].instructions[0]).is_reserved = 1;
                },
            ),
            ("persists must be zero or one", |one| {
                within!(one.composition[0].instruction_sets[0].instructions[0]).persists = 2;
            }),
            ("flipped must be zero or one", |one| {
                within!(one.composition[0].instruction_sets[0].instructions[0]).flipped = 2;
            }),
            ("waits must be zero or one", |one| {
                within!(one.composition[0].instruction_sets[0].instructions[0]).waits = 2;
            }),
            ("has_size must be zero or one", |one| {
                within!(one.composition[0].instruction_sets[0].instructions[0]).has_size = 2;
            }),
            ("has_crop must be zero or one", |one| {
                within!(one.composition[0].instruction_sets[1].instructions[0]).has_crop = 2;
            }),
            (
                "instruction fields that nothing would use must be zero",
                |one| {
                    within!(one.composition[0].instruction_sets[0].instructions[0]).has_size = 0;
                },
            ),
            (
                "instruction fields that nothing would use must be zero",
                |one| {
                    within!(one.composition[0].instruction_sets[1].instructions[0]).has_crop = 0;
                },
            ),
            (
                "instruction fields that nothing would use must be zero",
                |one| {
                    within!(one.composition[0].instruction_sets[1].instructions[0]).waits = 1;
                },
            ),
            ("extension reserved fields must be zero", |one| {
                within!(one.extensions[1]).reserved_bytes[2] = 1;
            }),
            ("has_frames must be zero or one", |one| {
                within!(one.extensions[0]).has_frames = 2;
            }),
            (
                "extension fields that nothing would use must be zero",
                |one| {
                    within!(one.extensions[0]).has_frames = 0;
                },
            ),
            (
                "extension fields that nothing would use must be zero",
                |one| {
                    within!(one.extensions[1].groups[0]).instruction_set_count = 0;
                },
            ),
            ("entity kind is not a known value", |one| {
                within!(one.metadata[1].entities[1]).kind = EMUELLA_J2K_JPX_OTHER;
            }),
            ("entity reserved fields must be zero", |one| {
                within!(one.metadata[1].entities[1]).reserved_bytes[0] = 1;
            }),
            ("entity fields that nothing would use must be zero", |one| {
                within!(one.metadata[1].entities[0]).number = 1;
            }),
            (
                "metadata fields that nothing would use must be zero",
                |one| {
                    within!(one.metadata[1].metadata[0]).contents = EMUELLA_J2K_JPX_METADATA_GROUP;
                },
            ),
            (
                "metadata place fields that nothing would use must be zero",
                |one| {
                    within!(one.metadata[6].metadata[0]).place_header = 1;
                },
            ),
        ],
    );
    refuses(
        &grouped,
        &[
            ("codestream group reserved fields must be zero", |one| {
                within!(one.codestream_groups[0]).reserved_bytes[6] = 1;
            }),
            ("has_parent must be zero or one", |one| {
                within!(one.codestream_groups[1]).has_parent = 2;
            }),
            (
                "codestream group fields that nothing would use must be zero",
                |one| {
                    within!(one.codestream_groups[0]).parent = 1;
                },
            ),
            (
                "a codestream group is in a group that comes before it",
                |one| {
                    within!(one.codestream_groups[1]).parent = 1;
                },
            ),
            (
                "a codestream group is in a group that comes before it",
                |one| {
                    within!(one.codestream_groups[3]).parent = usize::MAX;
                },
            ),
            // The item before it is a codestream.
            (
                "a codestream group is in a group that comes before it",
                |one| {
                    within!(one.codestream_groups[3]).parent = 2;
                },
            ),
            (
                "a codestream in no group is in the list of codestreams",
                |one| {
                    let item = within!(one.codestream_groups[2]);
                    (item.parent, item.has_parent) = (0, 0);
                },
            ),
        ],
    );
    refuses(
        &stages,
        &[(
            "codestream header fields that nothing would use must be zero",
            |one| {
                within!(one.default_codestream_header[0])
                    .sample_format
                    .is_signed = 1;
            },
        )],
    );
    refuses(
        &pieces,
        &[("contents reserved fields must be zero", |one| {
            one.reserved_bytes[0] = 1
        })],
    );
}

/// A count without its array, and an array that is not aligned.
#[test]
fn arrays_that_are_not_there_are_refused() {
    let [(_, layers), (_, pieces), (_, shown), ..] = jpx_contents(&grey_icc_profile());
    let grouped = grouped();
    let every = [&layers, &pieces, &shown, &grouped];
    macro_rules! absent {
        ($($name:literal: $contents:ident $raw:ident => $list:expr, $aligned:literal;)*) => {$(
            assert!(every.iter().any(|one| std::ptr::eq(*one, &$contents)));
            for unaligned in [false, true] {
                if unaligned && !$aligned {
                    continue;
                }
                let kept = Kept::default();
                #[allow(unused_mut)]
                let mut whole = kept.contents(&$contents);
                {
                    let $raw = &mut whole;
                    let list = &mut $list;
                    *list = if unaligned {
                        list.wrapping_byte_add(1)
                    } else {
                        ptr::null()
                    };
                }
                // SAFETY: The rest is kept, and this list is refused unread.
                let written = unsafe { write_raw(&whole) }.map(|file| file.len());
                let message = written.unwrap_err();
                assert!(message.starts_with(&invalid($name).trim_end()), "{message}");
            }
        )*};
    }
    absent! {
        "codestreams must be non-null": layers one => one.codestreams, true;
        "codestream data must be non-null": layers one => within!(one.codestreams[1]).data, false;
        "codestream pieces must": pieces one => within!(one.codestreams[0]).pieces, true;
        "codestream groups must": grouped one => one.codestream_groups, true;
        "piece order must be": pieces one => one.piece_order, true;
        "codestream_header": layers one => one.codestream_headers, true;
        "layer_header": layers one => one.layer_headers, true;
        "palette columns must":
            layers one => within!(one.codestream_headers[0]).palette_columns, false;
        "palette values must":
            layers one => within!(one.codestream_headers[0]).palette_values, false;
        "component mapping must":
            layers one => within!(one.codestream_headers[0]).component_mapping, true;
        "colors must be": layers one => within!(one.layer_headers[0]).colors, true;
        "color": layers one => within!(one.layer_headers[0].colors[0]).color, true;
        "color data must": layers one => within!(one.layer_headers[2].colors[0]).data, false;
        "channel definitions must":
            layers one => within!(one.layer_headers[0]).channel_definitions, true;
        "registration must": layers one => within!(one.layer_headers[0]).registration, true;
        "pixel formats must": layers one => within!(one.layer_headers[1]).pixel_formats, true;
        "chroma key must": layers one => within!(one.layer_headers[2]).chroma_key, false;
        "vendor features must": layers one => one.vendor_features, false;
        "instruction sets must":
            shown one => within!(one.composition[0]).instruction_sets, true;
        "instruction_set": shown one => within!(one.composition[0].instruction_sets[0]).set, true;
        "instruction":
            shown one => within!(one.composition[0].instruction_sets[0]).instructions, true;
        "extension": shown one => one.extensions, true;
        "codestream_header": shown one => within!(one.extensions[0]).codestream_headers, true;
        "extension groups must": shown one => within!(one.extensions[0]).groups, true;
        "layer_header": shown one => within!(one.extensions[0].groups[0]).layer_headers, true;
        "instruction sets must":
            shown one => within!(one.extensions[0].groups[0]).instruction_sets, true;
        "metadata must": shown one => one.metadata, true;
        "metadata": shown one => within!(one.metadata[0]).metadata, true;
        "metadata data must": shown one => within!(one.metadata[3]).data, false;
        "metadata entities must": shown one => within!(one.metadata[1]).entities, true;
    }

    // Nothing at all, and nowhere to put the file.
    // SAFETY: Null pointers are refused.
    unsafe {
        assert!(write_raw(ptr::null()).unwrap_err().contains("contents"));
        let kept = Kept::default();
        let raw = kept.contents(&pieces);
        let without = call(|error| emuella_j2k_jpx_write(&raw, ptr::null_mut(), error));
        assert!(refused(without.unwrap_err()).contains("encoded_output"));
    }
}

/// The structures of an array are as far apart as the caller says that they are
/// large, so that a later version of them can have more fields.
#[test]
fn larger_structures_are_read_at_their_own_distance() {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Larger<T> {
        known: T,
        later: [usize; 2],
    }
    fn enlarge<T: Copy + 'static>(kept: &Kept, list: &mut *const T, count: usize) {
        let items = (0..count).map(|index| {
            // SAFETY: The array was kept with `count` entries, which start with their size.
            let mut known = unsafe { *list.add(index) };
            let size: *mut usize = (&raw mut known).cast();
            // SAFETY: As above.
            unsafe { *size = size_of::<Larger<T>>() };
            Larger {
                known,
                later: [usize::MAX; 2],
            }
        });
        *list = kept.list(items.collect()).cast();
    }
    let [(_, layers), _, (_, shown), ..] = jpx_contents(&grey_icc_profile());
    for contents in [layers, shown] {
        let kept = Kept::default();
        let mut raw = kept.contents(&contents);
        enlarge(
            &kept,
            &mut raw.codestream_headers,
            raw.codestream_header_count,
        );
        enlarge(&kept, &mut raw.layer_headers, raw.layer_header_count);
        if raw.extension_count > 0 {
            enlarge(&kept, &mut raw.extensions, raw.extension_count);
            let raw = &raw;
            let sets = within!(raw.composition[0].instruction_sets[3]);
            enlarge(&kept, &mut sets.instructions, 2);
        }
        // SAFETY: The description and all that it names are kept.
        let written = unsafe { write_raw(&raw) };
        assert_eq!(written, Ok(write_jpx(&contents).unwrap()));

        // One that says that it is of another version than the first.
        let raw = &raw;
        within!(raw.layer_headers[1]).struct_size += 0;
        let second = raw
            .layer_headers
            .wrapping_byte_add(size_of::<Larger<EmuellaJ2kJpxLayerHeaderV0>>());
        // SAFETY: The second of the larger headers, which nothing else refers to.
        unsafe { at(second, 0) }.struct_size -= size_of::<usize>();
        // SAFETY: As above.
        let written = unsafe { write_raw(raw) };
        assert_eq!(
            written,
            Err(invalid("every layer_header must have one struct_size"))
        );
    }
}

/// A list that is named again is counted again, before it is read.
#[test]
fn entries_are_limited_however_they_are_named() {
    const HALF: usize = EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES / 2;
    let many = invalid("the lists of a JPX file have at most 1048576 entries together");
    let kept = Kept::default();
    let [_, (_, pieces), ..] = jpx_contents(&grey_icc_profile());
    let mut raw = kept.contents(&pieces);
    let mut source = *within!(raw.codestreams[0]);
    let own = source.pieces;
    // One entry is of the list of codestreams, so that both cannot be there.
    source.piece_count = HALF;
    source.pieces = kept.list(vec![1; HALF]);
    raw.codestreams = kept.list(vec![source; 2]);
    raw.codestream_count = 2;
    // SAFETY: The description and all that it names are kept.
    assert_eq!(unsafe { write_raw(&raw) }.as_ref(), Err(&many));

    // Nothing that is counted beyond the limit is read.
    source.pieces = own;
    source.piece_count = EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES;
    raw.codestreams = kept.one(source);
    raw.codestream_count = 1;
    // SAFETY: As above, and what is not there is refused unread.
    assert_eq!(unsafe { write_raw(&raw) }.as_ref(), Err(&many));
    for count in [EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES + 1, usize::MAX] {
        for change in [
            |raw: &mut Raw, count| raw.codestream_count = count,
            |raw: &mut Raw, count| raw.layer_header_count = count,
            |raw: &mut Raw, count| raw.metadata_count = count,
        ] {
            let mut raw = kept.contents(&pieces);
            raw.layer_headers = raw.default_layer_header;
            raw.metadata = ptr::dangling();
            change(&mut raw, count);
            // SAFETY: As above.
            assert_eq!(unsafe { write_raw(&raw) }.as_ref(), Err(&many));
        }
    }

    // Bytes have no such limit, and have to be in the address space.
    let mut raw = kept.contents(&pieces);
    within!(raw.codestreams[0]).data_bytes = usize::MAX;
    // SAFETY: As above.
    let written = unsafe { write_raw(&raw) };
    let expected = invalid("codestream data exceeds the address space");
    assert_eq!(written, Err(expected));
    raw = kept.contents(&pieces);
    within!(raw.default_layer_header[0]).struct_size = 1 << (usize::BITS - 1);
    raw.layer_headers = raw.default_layer_header;
    raw.layer_header_count = 2;
    raw.default_layer_header = ptr::null();
    // SAFETY: As above.
    let written = unsafe { write_raw(&raw) };
    let expected = invalid("layer_header exceeds the address space");
    assert_eq!(written, Err(expected));
}

/// The facade admits 32 groups in one another, and more are refused before they
/// are built.
#[test]
fn groups_in_groups_are_limited() {
    let kept = Kept::default();
    // Its one layer is of the second codestream, which is in no group.
    let mut pieces = grouped();
    pieces.codestream_groups.clear();
    pieces.piece_order.clear();
    let mut raw = kept.contents(&pieces);
    let whole = EmuellaJ2kJpxCodestreamSourceV0 {
        pieces: ptr::null(),
        piece_count: 0,
        ..*within!(raw.codestreams[0])
    };
    let source = kept.one(whole);
    let mut deep = |depth: usize| {
        let item = |index: usize, codestream| EmuellaJ2kJpxCodestreamItemV0 {
            codestream,
            parent: index.saturating_sub(1),
            has_parent: (index > 0).into(),
            reserved_bytes: [0; 7],
        };
        let mut items: Vec<_> = (0..depth).map(|index| item(index, ptr::null())).collect();
        items.push(item(depth, source));
        raw.codestream_group_count = items.len();
        raw.codestream_groups = kept.list(items);
        // SAFETY: The description and all that it names are kept.
        unsafe { write_raw(&raw) }
    };
    let found = (1..=33).take_while(|&depth| deep(depth).is_ok()).count();
    assert_eq!(found, 32);
    let mut facade = pieces.clone();
    let one = JpxCodestreamSource::new(pieces.codestreams[0].bytes.clone());
    let mut inside = JpxCodestreamItem::Codestream(one);
    for _ in 0..33 {
        inside = JpxCodestreamItem::Group(JpxCodestreamGroup::new(vec![inside]));
    }
    let JpxCodestreamItem::Group(group) = inside else {
        unreachable!();
    };
    facade.codestream_groups = vec![group];
    let error = write_jpx(&facade).unwrap_err();
    assert!(deep(33).unwrap_err().ends_with(&format!(" {error}\n")));
    for depth in [34, 100_000] {
        let expected = invalid("groups of codestreams are at most 32 deep");
        assert_eq!(deep(depth), Err(expected));
    }
}

/// Threads can write the same description, which nothing writes to, and what
/// is made of it is no part of it.
#[test]
fn threads_write_one_description() {
    let kept = Kept::default();
    let [.., (_, shown), _, _] = jpx_contents(&grey_icc_profile());
    let expected = write_jpx(&shown).unwrap();
    let raw = AtomicPtr::new(kept.one(kept.contents(&shown)).cast_mut());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..3 {
                    // SAFETY: The description is kept for the scope and only read.
                    let written = unsafe { write_raw(raw.load(Ordering::Relaxed)) };
                    assert_eq!(written.as_ref(), Ok(&expected));
                }
            });
        }
    });

    let mut output = ptr::null_mut();
    // SAFETY: As above, and the handle is released once, on another thread.
    unsafe {
        let status = emuella_j2k_jpx_write(raw.into_inner(), &mut output, ptr::null_mut());
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
    }
    drop(kept);
    let output = AtomicPtr::new(output);
    std::thread::spawn(move || {
        let (output, mut size) = (output.into_inner(), 0);
        let mut bytes = vec![0; expected.len()];
        // SAFETY: The handle is live until it is released.
        unsafe {
            emuella_j2k_encoded_size(output, &mut size, ptr::null_mut());
            let copied =
                emuella_j2k_encoded_copy(output, bytes.as_mut_ptr(), bytes.len(), ptr::null_mut());
            assert_eq!(copied, EMUELLA_J2K_STATUS_OK);
            emuella_j2k_encoded_destroy(output);
        }
        assert_eq!((size, bytes), (expected.len(), expected));
    })
    .join()
    .unwrap();
}
