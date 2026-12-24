/* Project-authored native journey that writes JPX files. jpx_fixtures.rs makes
 * the same files with the Rust facade. What follows describes one of them by
 * hand and the others from what reading them gives, and every file must have the
 * bytes of the facade's. */

ASSERT_LAYOUT(EmuellaJ2kJpxCodestreamSourceV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamSourceV0, data, 0);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamSourceV0, data_bytes, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamSourceV0, pieces, 16);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamSourceV0, piece_count, 24);
ASSERT_LAYOUT(EmuellaJ2kJpxCodestreamItemV0, 24, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamItemV0, codestream, 0);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamItemV0, parent, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamItemV0, has_parent, 16);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamItemV0, reserved_bytes, 17);
ASSERT_LAYOUT(EmuellaJ2kJpxPieceV0, 16, 8);
ASSERT_OFFSET(EmuellaJ2kJpxPieceV0, codestream, 0);
ASSERT_OFFSET(EmuellaJ2kJpxPieceV0, piece, 8);
ASSERT_LAYOUT(EmuellaJ2kJpxCodestreamHeaderV0, 104, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, component_formats, 16);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, component_format_count, 24);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, palette_columns, 32);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, palette_column_count, 40);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, palette_values, 48);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, palette_bytes, 56);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, component_mapping, 64);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, component_mapping_count, 72);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, width, 80);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, height, 84);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, component_count, 88);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, palette_entry_count, 90);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, sample_format, 92);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, unknown_color_space, 94);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, intellectual_property, 95);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, has_image_header, 96);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamHeaderV0, reserved_byte, 97);
ASSERT_LAYOUT(EmuellaJ2kJpxColorSourceV0, 16, 8);
ASSERT_OFFSET(EmuellaJ2kJpxColorSourceV0, color, 0);
ASSERT_OFFSET(EmuellaJ2kJpxColorSourceV0, data, 8);
ASSERT_LAYOUT(EmuellaJ2kJpxLayerHeaderV0, 136, 8);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, colors, 16);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, color_count, 24);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, channel_definitions, 32);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, channel_definition_count, 40);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, registration, 48);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, registration_count, 56);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, pixel_formats, 64);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, pixel_format_count, 72);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, chroma_key, 80);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, chroma_key_bytes, 88);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, capture_resolution, 96);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, default_display_resolution, 112);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, grid_x, 128);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, grid_y, 130);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, opacity, 132);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, chroma_key_channels, 133);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, has_capture_resolution, 134);
ASSERT_OFFSET(EmuellaJ2kJpxLayerHeaderV0, has_default_display_resolution, 135);
ASSERT_LAYOUT(EmuellaJ2kJpxInstructionSetSourceV0, 16, 8);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetSourceV0, set, 0);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetSourceV0, instructions, 8);
ASSERT_LAYOUT(EmuellaJ2kJpxCompositionV0, 48, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, instruction_sets, 16);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, instruction_set_count, 24);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, width, 32);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, height, 36);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, repeats, 40);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, repeats_forever, 41);
ASSERT_OFFSET(EmuellaJ2kJpxCompositionV0, reserved_bytes, 42);
ASSERT_LAYOUT(EmuellaJ2kJpxGroupSourceV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kJpxGroupSourceV0, layer_headers, 0);
ASSERT_OFFSET(EmuellaJ2kJpxGroupSourceV0, layer_header_count, 8);
ASSERT_OFFSET(EmuellaJ2kJpxGroupSourceV0, instruction_sets, 16);
ASSERT_OFFSET(EmuellaJ2kJpxGroupSourceV0, instruction_set_count, 24);
ASSERT_LAYOUT(EmuellaJ2kJpxExtensionSourceV0, 64, 8);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, codestream_headers, 16);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, codestream_header_count, 24);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, groups, 32);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, group_count, 40);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, repetitions, 48);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, frames, 52);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, start, 56);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, has_frames, 60);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionSourceV0, reserved_bytes, 61);
ASSERT_LAYOUT(EmuellaJ2kJpxMetadataSourceV0, 24, 8);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataSourceV0, metadata, 0);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataSourceV0, data, 8);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataSourceV0, entities, 16);
ASSERT_LAYOUT(EmuellaJ2kJpxVendorFeatureV0, 24, 1);
ASSERT_OFFSET(EmuellaJ2kJpxVendorFeatureV0, id, 0);
ASSERT_OFFSET(EmuellaJ2kJpxVendorFeatureV0, display, 16);
ASSERT_OFFSET(EmuellaJ2kJpxVendorFeatureV0, reserved_bytes, 17);
ASSERT_LAYOUT(EmuellaJ2kJpxContentsV0, 192, 8);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, codestreams, 16);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, codestream_count, 24);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, codestream_groups, 32);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, codestream_group_count, 40);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, piece_order, 48);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, piece_order_count, 56);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, default_codestream_header, 64);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, default_layer_header, 72);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, codestream_headers, 80);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, codestream_header_count, 88);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, layer_headers, 96);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, layer_header_count, 104);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, composition, 112);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, extensions, 120);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, extension_count, 128);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, metadata, 136);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, metadata_count, 144);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, stated_features, 152);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, stated_feature_count, 160);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, vendor_features, 168);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, vendor_feature_count, 176);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, baseline, 184);
ASSERT_OFFSET(EmuellaJ2kJpxContentsV0, reserved_bytes, 185);

/* The header of zeroed storage that is released with everything else that a
 * description names. The storage follows it, aligned for every type here. */
struct JpxKept {
  struct JpxKept *before;
  uint64_t alignment;
};

static void *jpx_keep(struct JpxKept **kept, size_t length) {
  struct JpxKept *one = (struct JpxKept *)calloc(1, sizeof(struct JpxKept) + length + 1);
  assert(one != NULL);
  one->before = *kept;
  *kept = one;
  return one + 1;
}

static void jpx_release(struct JpxKept *kept) {
  while (kept != NULL) {
    struct JpxKept *before = kept->before;
    free(kept);
    kept = before;
  }
}

/* An array of `count` in `*kept`. */
#define JPX_NEW(type, name, count) \
  type *name = (type *)jpx_keep(kept, sizeof(type) * (size_t)(count))

/* All `count` entries of a list, in an array of `*kept`. */
#define JPX_READ(type, name, count, call) \
  JPX_NEW(type, name, count);             \
  JPX_OK(call)

static EmuellaJ2kJpxCodestreamSourceV0 jpx_source(struct JpxKept **kept,
                                                  const EmuellaJ2kJpxFile *file, size_t index) {
  EmuellaJ2kEncoded *stream = NULL;
  EmuellaJ2kJpxCodestreamSourceV0 source;
  memset(&source, 0, sizeof(source));
  JPX_OK(emuella_j2k_jpx_file_read_codestream(file, index, &stream, NULL));
  JPX_OK(emuella_j2k_encoded_size(stream, &source.data_bytes, NULL));
  JPX_READ(uint8_t, bytes, source.data_bytes,
           emuella_j2k_encoded_copy(stream, bytes, source.data_bytes, NULL));
  emuella_j2k_encoded_destroy(stream);
  source.data = bytes;

  EmuellaJ2kJpxCodestreamV0 info;
  JPX_OK(emuella_j2k_jpx_file_codestream(file, index, 1, &info, NULL));
  JPX_READ(EmuellaJ2kJpxFragmentV0, fragments, info.fragment_count,
           emuella_j2k_jpx_file_fragment(file, index, 0, info.fragment_count, fragments, NULL));
  JPX_NEW(uint32_t, pieces, info.fragment_count);
  for (size_t at = 0; at < info.fragment_count; ++at)
    pieces[at] = fragments[at].length;
  source.pieces = pieces;
  source.piece_count = info.fragment_count;
  return source;
}

/* What the header of a codestream says, with its image header or without. */
static void jpx_codestream_header(struct JpxKept **kept, const EmuellaJ2kJpxFile *file,
                                  size_t index, int with_image,
                                  EmuellaJ2kJpxCodestreamHeaderV0 *header) {
  EmuellaJ2kJpxCodestreamV0 info;
  JPX_OK(emuella_j2k_jpx_file_codestream(file, index, 1, &info, NULL));
  if (with_image) {
    size_t count = info.component_count;
    JPX_READ(EmuellaJ2kSampleFormatV0, formats, count,
             emuella_j2k_jpx_file_component_format(file, index, 0, count, formats, NULL));
    header->component_formats = formats;
    header->component_format_count = count;
    header->width = info.width;
    header->height = info.height;
    header->component_count = info.component_count;
    header->sample_format = info.sample_format;
    header->unknown_color_space = info.unknown_color_space;
    header->intellectual_property = info.intellectual_property;
    header->has_image_header = info.has_image_header;
  }
  size_t columns = info.palette_column_count, length = info.palette_bytes;
  JPX_READ(EmuellaJ2kSampleFormatV0, formats, columns,
           emuella_j2k_jpx_file_palette_column(file, index, 0, columns, formats, NULL));
  JPX_READ(uint8_t, palette, length,
           emuella_j2k_jpx_file_copy_palette(file, index, palette, length, NULL));
  size_t channels = info.component_mapping_count;
  JPX_READ(EmuellaJ2kFileChannelSourceV0, mapping, channels,
           emuella_j2k_jpx_file_component_mapping(file, index, 0, channels, mapping, NULL));
  header->palette_columns = formats;
  header->palette_column_count = columns;
  header->palette_values = palette;
  header->palette_bytes = length;
  header->palette_entry_count = info.palette_entry_count;
  header->component_mapping = mapping;
  header->component_mapping_count = channels;
}

/* What the header of a layer says, and what it leaves to the file. */
static void jpx_layer_header(struct JpxKept **kept, const EmuellaJ2kJpxFile *file, size_t index,
                             EmuellaJ2kJpxLayerHeaderV0 *header) {
  EmuellaJ2kJpxLayerV0 info;
  JPX_OK(emuella_j2k_jpx_file_layer(file, index, 1, &info, NULL));
  size_t count = info.color_count;
  JPX_READ(EmuellaJ2kJpxColorV0, colors, count,
           emuella_j2k_jpx_file_color(file, index, 0, count, colors, NULL));
  JPX_NEW(EmuellaJ2kJpxColorSourceV0, sources, count);
  for (size_t at = 0; at < count; ++at) {
    size_t length = colors[at].data_bytes;
    JPX_READ(uint8_t, data, length,
             emuella_j2k_jpx_file_copy_color(file, index, at, data, length, NULL));
    sources[at].color = &colors[at];
    sources[at].data = data;
  }
  header->colors = sources;
  header->color_count = count;

  count = info.channel_definition_count;
  JPX_READ(EmuellaJ2kFileChannelDefinitionV0, definitions, count,
           emuella_j2k_jpx_file_channel_definition(file, index, 0, count, definitions, NULL));
  header->channel_definitions = definitions;
  header->channel_definition_count = count;

  count = info.registration_count;
  JPX_READ(EmuellaJ2kJpxRegistrationV0, registration, count,
           emuella_j2k_jpx_file_registration(file, index, 0, count, registration, NULL));
  header->registration = registration;
  header->registration_count = count;
  header->grid_x = info.grid_x;
  header->grid_y = info.grid_y;

  count = info.pixel_format_count;
  JPX_READ(EmuellaJ2kJpxPixelFormatV0, formats, count,
           emuella_j2k_jpx_file_pixel_format(file, index, 0, count, formats, NULL));
  header->pixel_formats = formats;
  header->pixel_format_count = count;

  count = info.chroma_key_bytes;
  JPX_READ(uint8_t, key, count,
           emuella_j2k_jpx_file_copy_chroma_key(file, index, key, count, NULL));
  header->chroma_key = key;
  header->chroma_key_bytes = count;
  header->chroma_key_channels = info.chroma_key_channels;
  header->opacity = info.opacity;
  header->capture_resolution = info.capture_resolution;
  header->default_display_resolution = info.default_display_resolution;
  header->has_capture_resolution = info.has_capture_resolution;
  header->has_default_display_resolution = info.has_default_display_resolution;
}

/* Headers that leave everything to the file, or null for none. */
static EmuellaJ2kJpxCodestreamHeaderV0 *jpx_codestream_headers(struct JpxKept **kept,
                                                               size_t count) {
  JPX_NEW(EmuellaJ2kJpxCodestreamHeaderV0, headers, count);
  for (size_t index = 0; index < count; ++index)
    ENCODE_INIT(headers[index]);
  return headers;
}

static EmuellaJ2kJpxLayerHeaderV0 *jpx_layer_headers(struct JpxKept **kept, size_t count) {
  JPX_NEW(EmuellaJ2kJpxLayerHeaderV0, headers, count);
  for (size_t index = 0; index < count; ++index)
    ENCODE_INIT(headers[index]);
  return headers;
}

static EmuellaJ2kJpxInstructionSetSourceV0 *jpx_instruction_sets(struct JpxKept **kept,
                                                                 const EmuellaJ2kJpxFile *file,
                                                                 size_t first, size_t count) {
  JPX_READ(EmuellaJ2kJpxInstructionSetV0, sets, count,
           emuella_j2k_jpx_file_instruction_set(file, first, count, sets, NULL));
  JPX_NEW(EmuellaJ2kJpxInstructionSetSourceV0, sources, count);
  for (size_t index = 0; index < count; ++index) {
    size_t length = sets[index].instruction_count;
    JPX_READ(EmuellaJ2kJpxInstructionV0, instructions, length,
             emuella_j2k_jpx_file_instruction(file, first + index, 0, length, instructions, NULL));
    sources[index].set = &sets[index];
    sources[index].instructions = instructions;
  }
  return sources;
}

/* The composition, extensions and metadata of a file, whose extensions have no
 * header that says anything. */
static void jpx_presentation(struct JpxKept **kept, const EmuellaJ2kJpxFile *file,
                             const EmuellaJ2kJpxFileInfoV0 *info,
                             EmuellaJ2kJpxContentsV0 *contents) {
  if (info->has_composition) {
    JPX_NEW(EmuellaJ2kJpxCompositionV0, composition, 1);
    ENCODE_INIT(*composition);
    composition->instruction_set_count = info->composition_instruction_set_count;
    composition->instruction_sets =
        jpx_instruction_sets(kept, file, 0, composition->instruction_set_count);
    composition->width = info->composition_width;
    composition->height = info->composition_height;
    composition->repeats = info->composition_repeats;
    composition->repeats_forever = info->composition_repeats_forever;
    contents->composition = composition;
  }

  size_t count = info->extension_count;
  JPX_READ(EmuellaJ2kJpxExtensionV0, extensions, count,
           emuella_j2k_jpx_file_extension(file, 0, count, extensions, NULL));
  JPX_NEW(EmuellaJ2kJpxExtensionSourceV0, sources, count);
  for (size_t index = 0; index < count; ++index) {
    const EmuellaJ2kJpxExtensionV0 *one = &extensions[index];
    JPX_READ(EmuellaJ2kJpxGroupV0, groups, one->group_count,
             emuella_j2k_jpx_file_group(file, index, 0, one->group_count, groups, NULL));
    JPX_NEW(EmuellaJ2kJpxGroupSourceV0, parts, one->group_count);
    for (size_t at = 0; at < one->group_count; ++at) {
      parts[at].layer_headers = jpx_layer_headers(kept, groups[at].layer_header_count);
      parts[at].layer_header_count = groups[at].layer_header_count;
      parts[at].instruction_sets = jpx_instruction_sets(
          kept, file, groups[at].first_instruction_set, groups[at].instruction_set_count);
      parts[at].instruction_set_count = groups[at].instruction_set_count;
    }
    ENCODE_INIT(sources[index]);
    sources[index].codestream_headers =
        jpx_codestream_headers(kept, one->codestream_header_count);
    sources[index].codestream_header_count = one->codestream_header_count;
    sources[index].groups = parts;
    sources[index].group_count = one->group_count;
    sources[index].repetitions = one->repetitions;
    sources[index].frames = one->frames;
    sources[index].start = one->start;
    sources[index].has_frames = one->has_frames;
  }
  contents->extensions = sources;
  contents->extension_count = count;

  count = info->metadata_count;
  JPX_READ(EmuellaJ2kJpxMetadataV0, metadata, count,
           emuella_j2k_jpx_file_metadata(file, 0, count, metadata, NULL));
  JPX_NEW(EmuellaJ2kJpxMetadataSourceV0, boxes, count);
  for (size_t index = 0; index < count; ++index) {
    size_t length = metadata[index].data_bytes, entries = metadata[index].entity_count;
    JPX_READ(uint8_t, data, length,
             emuella_j2k_jpx_file_copy_metadata(file, index, 1, data, length, NULL));
    JPX_NEW(EmuellaJ2kJpxEntityV0, entities, entries);
    if (metadata[index].contents == EMUELLA_J2K_JPX_METADATA_NUMBER_LIST)
      JPX_OK(emuella_j2k_jpx_file_entities(file, index, 0, 0, entries, entities, NULL));
    boxes[index].metadata = &metadata[index];
    boxes[index].data = data;
    boxes[index].entities = entities;
  }
  contents->metadata = boxes;
  contents->metadata_count = count;
}

/* The features that a vendor defines, all of which are needed to display. */
static void jpx_vendor_features(struct JpxKept **kept, const EmuellaJ2kJpxFile *file,
                                const EmuellaJ2kJpxFileInfoV0 *info,
                                EmuellaJ2kJpxContentsV0 *contents) {
  size_t count = info->requirement_count;
  JPX_READ(EmuellaJ2kJpxRequirementV0, requirements, count,
           emuella_j2k_jpx_file_requirement(file, 0, count, requirements, NULL));
  JPX_NEW(EmuellaJ2kJpxVendorFeatureV0, features, count);
  for (size_t index = 0; index < count; ++index) {
    if (!requirements[index].is_vendor)
      continue;
    EmuellaJ2kJpxVendorFeatureV0 *one = &features[contents->vendor_feature_count++];
    memcpy(one->id, requirements[index].vendor_id, sizeof(one->id));
    one->display = 1;
  }
  contents->vendor_features = features;
}

/* The message of an error, which is released. */
static void jpx_message(EmuellaJ2kError *error, char *message, size_t capacity) {
  size_t length = 0;
  JPX_OK(emuella_j2k_error_message_size(error, &length));
  assert(length < capacity);
  JPX_OK(emuella_j2k_error_message_copy(error, (uint8_t *)message, length));
  message[length] = 0;
  emuella_j2k_error_destroy(error);
}

/* The bytes that `contents` are written as, in storage to free. */
static uint8_t *jpx_written(const EmuellaJ2kJpxContentsV0 *contents, size_t *length) {
  EmuellaJ2kEncoded *output = NULL;
  EmuellaJ2kError *error = NULL;
  if (emuella_j2k_jpx_write(contents, &output, &error) != EMUELLA_J2K_STATUS_OK) {
    char message[256];
    jpx_message(error, message, sizeof(message));
    fprintf(stderr, "%s\n", message);
  }
  assert(output != NULL && error == NULL);
  JPX_OK(emuella_j2k_encoded_size(output, length, NULL));
  uint8_t *bytes = (uint8_t *)malloc(*length);
  assert(bytes != NULL);
  JPX_OK(emuella_j2k_encoded_copy(output, bytes, *length, NULL));
  emuella_j2k_encoded_destroy(output);
  return bytes;
}

/* The file `name` of the facade is what `contents` are written as. */
static void jpx_same_file(const char *directory, const char *name,
                          const EmuellaJ2kJpxContentsV0 *contents) {
  char path[64];
  size_t length = 0, written = 0;
  assert(snprintf(path, sizeof(path), "jpx-%s.jpx", name) > 0);
  uint8_t *expected = general_read_file(directory, path, &length);
  uint8_t *actual = jpx_written(contents, &written);
  if (written != length || memcmp(actual, expected, length) != 0)
    fprintf(stderr, "%s is written otherwise\n", name);
  assert(written == length && memcmp(actual, expected, length) == 0);
  free(actual);
  free(expected);
}

/* Nothing is written of what is refused, and the message says why. */
static void jpx_refused_with(EmuellaJ2kStatus expected, const EmuellaJ2kJpxContentsV0 *contents,
                             const char *message) {
  EmuellaJ2kEncoded *output = (EmuellaJ2kEncoded *)(uintptr_t)1;
  EmuellaJ2kError *error = NULL;
  char actual[256];
  EmuellaJ2kStatus status = emuella_j2k_jpx_write(contents, &output, &error);
  assert(output == NULL && error != NULL);
  jpx_message(error, actual, sizeof(actual));
  if (strstr(actual, message) == NULL)
    fprintf(stderr, "%s\n", actual);
  assert(strstr(actual, message) != NULL && status == expected);
}

static void jpx_not_written(const EmuellaJ2kJpxContentsV0 *contents, const char *message) {
  jpx_refused_with(EMUELLA_J2K_STATUS_INVALID_ARGUMENT, contents, message);
}

/* Described by hand, with a codestream that came from a file. */
static void test_jpx_write_still(const char *directory) {
  static const uint8_t XML[] = {'<', 's', 't', 'i', 'l', 'l', '/', '>'};
  struct JpxKept *all = NULL, **kept = &all;
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "jpx-still.jpx", &length);
  EmuellaJ2kJpxFileInfoV0 info;
  EmuellaJ2kJpxFile *file = jpx_open(bytes, length, &info);
  free(bytes);
  EmuellaJ2kJpxCodestreamSourceV0 stream = jpx_source(kept, file, 0);
  emuella_j2k_jpx_file_destroy(file);
  /* The whole codestream is one piece. */
  stream.pieces = NULL;
  stream.piece_count = 0;

  EmuellaJ2kJpxColorV0 rgb;
  ENCODE_INIT(rgb);
  rgb.method = EMUELLA_J2K_JPX_COLOR_ENUMERATED;
  rgb.space = 16;
  rgb.approximation = 1;
  EmuellaJ2kJpxColorSourceV0 color;
  memset(&color, 0, sizeof(color));
  color.color = &rgb;
  EmuellaJ2kJpxLayerHeaderV0 layer;
  ENCODE_INIT(layer);
  layer.colors = &color;
  layer.color_count = 1;
  EmuellaJ2kJpxMetadataV0 xml;
  ENCODE_INIT(xml);
  memcpy(xml.box_type, "xml ", 4);
  xml.contents = EMUELLA_J2K_JPX_METADATA_CONTENTS;
  xml.data_bytes = sizeof(XML);
  EmuellaJ2kJpxMetadataSourceV0 metadata;
  memset(&metadata, 0, sizeof(metadata));
  metadata.metadata = &xml;
  metadata.data = XML;
  EmuellaJ2kJpxContentsV0 contents;
  ENCODE_INIT(contents);
  contents.codestreams = &stream;
  contents.codestream_count = 1;
  contents.default_layer_header = &layer;
  contents.metadata = &metadata;
  contents.metadata_count = 1;
  contents.baseline = 1;
  jpx_same_file(directory, "still", &contents);

  jpx_not_written(NULL, "contents");
  assert(emuella_j2k_jpx_write(&contents, NULL, NULL) == EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  contents.baseline = 2;
  jpx_not_written(&contents, "baseline must be zero or one");
  contents.baseline = 1;
  contents.metadata = NULL;
  jpx_not_written(&contents, "metadata must be non-null");
  contents.metadata = &metadata;
  contents.metadata_count = (size_t)EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES + 1;
  jpx_not_written(&contents, "entries together");
  contents.metadata_count = 1;
  xml.parent = 1;
  jpx_not_written(&contents, "nothing would use");
  xml.parent = 0;
  /* A rule of the format, which the library checks and not this interface. */
  rgb.approximation = 0;
  jpx_refused_with(EMUELLA_J2K_STATUS_INVALID_INPUT, &contents, "APPROX");
  jpx_release(all);
}

/* A codestream whose pieces are in another order, and then in a group in a group
 * behind the one that the layer has. */
static void test_jpx_write_groups(const char *directory) {
  struct JpxKept *all = NULL, **kept = &all;
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "jpx-pieces.jpx", &length);
  EmuellaJ2kJpxFileInfoV0 info;
  EmuellaJ2kJpxFile *file = jpx_open(bytes, length, &info);
  free(bytes);
  EmuellaJ2kJpxCodestreamSourceV0 stream = jpx_source(kept, file, 0);
  assert(stream.piece_count == 2);
  JPX_NEW(EmuellaJ2kJpxPieceV0, order, 2);
  order[0].piece = 1;
  EmuellaJ2kJpxLayerHeaderV0 *layer = jpx_layer_headers(kept, 1);
  jpx_layer_header(kept, file, 0, layer);
  emuella_j2k_jpx_file_destroy(file);

  EmuellaJ2kJpxContentsV0 contents;
  ENCODE_INIT(contents);
  contents.codestreams = &stream;
  contents.codestream_count = 1;
  contents.piece_order = order;
  contents.piece_order_count = 2;
  contents.default_layer_header = layer;
  jpx_same_file(directory, "pieces", &contents);

  JPX_NEW(EmuellaJ2kJpxCodestreamItemV0, items, 3);
  items[1].has_parent = 1;
  items[2].has_parent = 1;
  items[2].parent = 1;
  items[2].codestream = &stream;
  EmuellaJ2kJpxCodestreamSourceV0 whole = stream;
  whole.pieces = NULL;
  whole.piece_count = 0;
  /* The one layer has the first codestream alone. */
  JPX_NEW(EmuellaJ2kJpxRegistrationV0, registration, 1);
  registration->resolution_x = registration->resolution_y = 1;
  EmuellaJ2kJpxLayerHeaderV0 *layers = jpx_layer_headers(kept, 1);
  layers->registration = registration;
  layers->registration_count = 1;
  layers->grid_x = layers->grid_y = 1;
  order[0].codestream = order[1].codestream = 1;
  contents.codestreams = &whole;
  contents.codestream_groups = items;
  contents.codestream_group_count = 3;
  contents.layer_headers = layers;
  contents.layer_header_count = 1;
  bytes = jpx_written(&contents, &length);
  file = jpx_open(bytes, length, &info);
  free(bytes);
  assert(info.departure_count == 0 && info.layer_count == 1);
  assert(info.codestream_count == 2 && info.top_level_codestream_count == 1);
  EmuellaJ2kJpxCodestreamSourceV0 again = jpx_source(kept, file, 1);
  assert(again.data_bytes == stream.data_bytes && again.piece_count == 2);
  assert(memcmp(again.data, stream.data, again.data_bytes) == 0);
  assert(memcmp(again.pieces, stream.pieces, 2 * sizeof(uint32_t)) == 0);
  emuella_j2k_jpx_file_destroy(file);

  items[2].parent = 2;
  jpx_not_written(&contents, "a group that comes before it");
  jpx_release(all);
}

/* A file that is written again from what reading it gives. */
static void test_jpx_write_again(const char *directory, const char *name) {
  int described = strcmp(name, "described") == 0, stages = strcmp(name, "stages") == 0;
  struct JpxKept *all = NULL, **kept = &all;
  char path[64];
  size_t length = 0;
  assert(snprintf(path, sizeof(path), "jpx-%s.jpx", name) > 0);
  uint8_t *bytes = general_read_file(directory, path, &length);
  EmuellaJ2kJpxFileInfoV0 info;
  EmuellaJ2kJpxFile *file = jpx_open(bytes, length, &info);
  free(bytes);

  EmuellaJ2kJpxContentsV0 contents;
  ENCODE_INIT(contents);
  JPX_NEW(EmuellaJ2kJpxCodestreamSourceV0, streams, info.codestream_count);
  for (size_t index = 0; index < info.codestream_count; ++index)
    streams[index] = jpx_source(kept, file, index);
  contents.codestreams = streams;
  contents.codestream_count = info.codestream_count;

  EmuellaJ2kJpxLayerHeaderV0 *layer = jpx_layer_headers(kept, 1);
  EmuellaJ2kJpxCodestreamHeaderV0 *codestream = jpx_codestream_headers(kept, 1);
  contents.default_layer_header = layer;
  contents.default_codestream_header = codestream;
  size_t layers = info.base_layer_count, codestreams = info.codestream_count;
  if (stages) {
    jpx_codestream_header(kept, file, 0, 1, codestream);
    jpx_layer_header(kept, file, 0, layer);
  } else if (described) {
    /* The file says the colour of the second layer, and each layer has its own. */
    EmuellaJ2kJpxLayerHeaderV0 *headers = jpx_layer_headers(kept, layers);
    for (size_t index = 0; index < layers; ++index)
      jpx_layer_header(kept, file, index, &headers[index]);
    layer->colors = headers[1].colors;
    layer->color_count = 1;
    contents.layer_headers = headers;
    contents.layer_header_count = layers;
    EmuellaJ2kJpxCodestreamHeaderV0 *heads = jpx_codestream_headers(kept, codestreams);
    for (size_t index = 0; index < codestreams; ++index)
      jpx_codestream_header(kept, file, index, 0, &heads[index]);
    contents.codestream_headers = heads;
    contents.codestream_header_count = codestreams;
  } else {
    /* Every layer has what the file says, and the headers say nothing. */
    JPX_READ(EmuellaJ2kJpxExtensionV0, extension, 1,
             emuella_j2k_jpx_file_extension(file, 0, 1, extension, NULL));
    codestreams = extension->first_codestream;
    jpx_layer_header(kept, file, 0, layer);
    layer->registration = NULL;
    layer->registration_count = 0;
    layer->grid_x = layer->grid_y = 0;
    contents.layer_headers = jpx_layer_headers(kept, layers);
    contents.layer_header_count = layers;
    contents.codestream_headers = jpx_codestream_headers(kept, codestreams);
    contents.codestream_header_count = codestreams;
  }
  jpx_presentation(kept, file, &info, &contents);
  jpx_vendor_features(kept, file, &info, &contents);
  /* Nothing that is written comes from the file any more. */
  emuella_j2k_jpx_file_destroy(file);
  jpx_same_file(directory, name, &contents);
  jpx_release(all);
}

static void test_jpx_write(const char *directory) {
  test_jpx_write_still(directory);
  test_jpx_write_groups(directory);
  test_jpx_write_again(directory, "described");
  test_jpx_write_again(directory, "presented");
  test_jpx_write_again(directory, "stages");
}
