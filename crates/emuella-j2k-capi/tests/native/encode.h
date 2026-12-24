/* Project-authored native journey over encoding. Each function below describes
 * an image of encode_fixtures.rs, and the bytes must be those that the Rust
 * facade gave the fixture generator for the same description. */

ASSERT_LAYOUT(EmuellaJ2kEncodeStepV0, 4, 2);
ASSERT_OFFSET(EmuellaJ2kEncodeStepV0, exponent, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeStepV0, reserved_byte, 1);
ASSERT_OFFSET(EmuellaJ2kEncodeStepV0, mantissa, 2);
ASSERT_LAYOUT(EmuellaJ2kPrecinctV0, 2, 1);
ASSERT_OFFSET(EmuellaJ2kPrecinctV0, width_exponent, 0);
ASSERT_OFFSET(EmuellaJ2kPrecinctV0, height_exponent, 1);
ASSERT_LAYOUT(EmuellaJ2kEncodeCodingV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, decomposition_levels, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, code_block_width_exponent, 17);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, code_block_height_exponent, 18);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, code_block_style, 19);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, block_coder, 20);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, ht_passes, 21);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, precinct_count, 22);
ASSERT_OFFSET(EmuellaJ2kEncodeCodingV0, precincts, 24);
ASSERT_LAYOUT(EmuellaJ2kEncodeComponentV0, 128, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, samples, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, sample_bytes, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, stride_bytes, 32);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, step_bytes, 40);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, coding, 48);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, steps, 56);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, step_count, 64);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, bits_per_sample, 68);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, is_signed, 69);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, big_endian, 70);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, horizontal_separation, 71);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, vertical_separation, 72);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, quantization, 73);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, has_guard_bits, 74);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, guard_bits, 75);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, reserved_word, 76);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, region_mask, 80);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, region_mask_bytes, 88);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, region_mask_stride_bytes, 96);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, region_x, 104);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, region_y, 108);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, region_width, 112);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, region_height, 116);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, region, 120);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentV0, region_reserved_bytes, 121);
ASSERT_LAYOUT(EmuellaJ2kEncodeImageV0, 48, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, width, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, height, 20);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, x_origin, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, y_origin, 28);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, components, 32);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, component_count, 40);
ASSERT_OFFSET(EmuellaJ2kEncodeImageV0, reserved_word, 44);
ASSERT_LAYOUT(EmuellaJ2kEncodeOptionsV0, 64, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, coding, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, tile_width, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, tile_height, 28);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, tile_x_origin, 32);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, tile_y_origin, 36);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, progression, 40);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, component_transform, 41);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, tile_parts, 42);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, reserved_bytes, 43);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, frame_rate_frames, 48);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, frame_rate_seconds, 52);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, profile, 56);
ASSERT_OFFSET(EmuellaJ2kEncodeOptionsV0, profile_reserved_bytes, 57);
ASSERT_LAYOUT(EmuellaJ2kEncodeVolumeV0, 12, 2);
ASSERT_OFFSET(EmuellaJ2kEncodeVolumeV0, progression, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeVolumeV0, first_resolution, 1);
ASSERT_OFFSET(EmuellaJ2kEncodeVolumeV0, end_resolution, 2);
ASSERT_OFFSET(EmuellaJ2kEncodeVolumeV0, reserved_byte, 3);
ASSERT_OFFSET(EmuellaJ2kEncodeVolumeV0, first_component, 4);
ASSERT_OFFSET(EmuellaJ2kEncodeVolumeV0, end_component, 6);
ASSERT_OFFSET(EmuellaJ2kEncodeVolumeV0, end_layer, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeVolumeV0, reserved_short, 10);
ASSERT_LAYOUT(EmuellaJ2kEncodeTileProgressionV0, 16, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeTileProgressionV0, volumes, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeTileProgressionV0, volume_count, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeTileProgressionV0, tile, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeTileProgressionV0, reserved_short, 14);
ASSERT_LAYOUT(EmuellaJ2kEncodeCommentV0, 24, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeCommentV0, data, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeCommentV0, data_bytes, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeCommentV0, kind, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeCommentV0, reserved_bytes, 17);
ASSERT_LAYOUT(EmuellaJ2kEncodeMarkersV0, 80, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, progression_volumes, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, tile_progressions, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, comments, 32);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, layer_values, 40);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, progression_volume_count, 48);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, tile_progression_count, 52);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, comment_count, 56);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, layer_count, 60);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, layers, 64);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, start_of_packet, 65);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, end_of_packet_header, 66);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, tile_part_lengths, 67);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, packet_lengths, 68);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, packet_headers, 69);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, reserved_bytes, 70);
ASSERT_OFFSET(EmuellaJ2kEncodeMarkersV0, part2, 72);
ASSERT_LAYOUT(EmuellaJ2kEncodeControlV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeControlV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeControlV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeControlV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeControlV0, max_working_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeControlV0, max_output_bytes, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeControlV0, max_threads, 32);
ASSERT_OFFSET(EmuellaJ2kEncodeControlV0, reserved_word, 36);
ASSERT_LAYOUT(EmuellaJ2kEncodeRequirementsV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeRequirementsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeRequirementsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeRequirementsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeRequirementsV0, component_samples, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeRequirementsV0, code_blocks, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeRequirementsV0, working_bytes, 32);
ASSERT_LAYOUT(EmuellaJ2kSampleFormatV0, 2, 1);
ASSERT_OFFSET(EmuellaJ2kSampleFormatV0, bits_per_sample, 0);
ASSERT_OFFSET(EmuellaJ2kSampleFormatV0, is_signed, 1);
ASSERT_LAYOUT(EmuellaJ2kFileImageHeaderV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kFileImageHeaderV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kFileImageHeaderV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kFileImageHeaderV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kFileImageHeaderV0, width, 16);
ASSERT_OFFSET(EmuellaJ2kFileImageHeaderV0, height, 20);
ASSERT_OFFSET(EmuellaJ2kFileImageHeaderV0, components, 24);
ASSERT_OFFSET(EmuellaJ2kFileImageHeaderV0, component_count, 32);
ASSERT_OFFSET(EmuellaJ2kFileImageHeaderV0, reserved_word, 36);
ASSERT_LAYOUT(EmuellaJ2kFileChannelSourceV0, 6, 2);
ASSERT_OFFSET(EmuellaJ2kFileChannelSourceV0, component, 0);
ASSERT_OFFSET(EmuellaJ2kFileChannelSourceV0, column, 2);
ASSERT_OFFSET(EmuellaJ2kFileChannelSourceV0, kind, 4);
ASSERT_OFFSET(EmuellaJ2kFileChannelSourceV0, reserved_byte, 5);
ASSERT_LAYOUT(EmuellaJ2kFilePaletteV0, 56, 8);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, columns, 16);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, values, 24);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, channels, 32);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, value_count, 40);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, column_count, 44);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, channel_count, 48);
ASSERT_OFFSET(EmuellaJ2kFilePaletteV0, reserved_word, 52);
ASSERT_LAYOUT(EmuellaJ2kFileChannelDefinitionV0, 6, 2);
ASSERT_OFFSET(EmuellaJ2kFileChannelDefinitionV0, channel, 0);
ASSERT_OFFSET(EmuellaJ2kFileChannelDefinitionV0, kind, 2);
ASSERT_OFFSET(EmuellaJ2kFileChannelDefinitionV0, association, 4);
ASSERT_LAYOUT(EmuellaJ2kFileMetadataV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kFileMetadataV0, data, 0);
ASSERT_OFFSET(EmuellaJ2kFileMetadataV0, data_bytes, 8);
ASSERT_OFFSET(EmuellaJ2kFileMetadataV0, ids, 16);
ASSERT_OFFSET(EmuellaJ2kFileMetadataV0, id_count, 24);
ASSERT_OFFSET(EmuellaJ2kFileMetadataV0, kind, 28);
ASSERT_OFFSET(EmuellaJ2kFileMetadataV0, reserved_bytes, 29);
ASSERT_LAYOUT(EmuellaJ2kFileOptionsV0, 120, 8);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, format, 16);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, color, 17);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, has_capture_resolution, 18);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, has_display_resolution, 19);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, channel_count, 20);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, icc_profile, 24);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, icc_profile_bytes, 32);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, header, 40);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, palette, 48);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, channels, 56);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, metadata, 64);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, metadata_count, 72);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, reserved_word, 76);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, capture, 80);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, display, 96);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, primaries, 112);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, transfer, 114);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, matrix, 116);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, full_range, 118);
ASSERT_OFFSET(EmuellaJ2kFileOptionsV0, color_reserved_byte, 119);
ASSERT_LAYOUT(EmuellaJ2kWriterV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kWriterV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kWriterV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kWriterV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kWriterV0, context, 16);
ASSERT_OFFSET(EmuellaJ2kWriterV0, write, 24);
ASSERT_OFFSET(EmuellaJ2kWriterV0, max_piece_bytes, 32);

#define ENCODE_INIT(value)                      \
  do {                                          \
    memset(&(value), 0, sizeof(value));         \
    (value).struct_size = sizeof(value);        \
    (value).abi_version = EMUELLA_J2K_ABI_VERSION; \
  } while (0)

#define ENCODE_COUNT(array) (uint32_t)(sizeof(array) / sizeof((array)[0]))

static uint32_t encode_sample(uint32_t c, uint32_t x, uint32_t y) {
  return x * 7 + y * 13 + c * 29 + (x * y) % 17;
}

struct EncodeSink {
  uint8_t *bytes;
  size_t capacity, length, largest, refuse_at;
  EmuellaJ2kStatus refusal;
};

static EmuellaJ2kStatus encode_sink_write(void *context, uint64_t offset, const uint8_t *bytes,
                                          size_t length) {
  struct EncodeSink *sink = (struct EncodeSink *)context;
  assert(offset == sink->length && length > 0 && length <= sink->capacity - sink->length);
  if (sink->length >= sink->refuse_at) return sink->refusal;
  memcpy(sink->bytes + sink->length, bytes, length);
  sink->length += length;
  if (length > sink->largest) sink->largest = length;
  return EMUELLA_J2K_STATUS_OK;
}

/* Read `encoded` in both ways, compare it with the facade's bytes and destroy it. */
static void encode_compare(EmuellaJ2kEncoded *encoded, const char *directory, const char *name) {
  size_t expected_length = 0;
  uint8_t *expected = general_read_file(directory, name, &expected_length);
  EmuellaJ2kError *error = NULL;
  size_t size = 0;
  assert(encoded != NULL);
  assert(emuella_j2k_encoded_size(encoded, &size, &error) == EMUELLA_J2K_STATUS_OK);
  assert(error == NULL && size == expected_length);

  uint8_t *bytes = (uint8_t *)malloc(size + 1);
  assert(bytes != NULL);
  memset(bytes, 0xa5, size + 1);
  assert(emuella_j2k_encoded_copy(encoded, bytes, size - 1, &error) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(error != NULL && bytes[0] == 0xa5 && bytes[size - 2] == 0xa5);
  emuella_j2k_error_destroy(error);
  assert(emuella_j2k_encoded_copy(encoded, bytes, size + 1, &error) == EMUELLA_J2K_STATUS_OK);
  assert(error == NULL && memcmp(bytes, expected, size) == 0 && bytes[size] == 0xa5);

  EmuellaJ2kWriterV0 writer;
  ENCODE_INIT(writer);
  struct EncodeSink sink;
  memset(&sink, 0, sizeof(sink));
  sink.bytes = bytes;
  sink.capacity = size;
  sink.refuse_at = 100;
  sink.refusal = 28;
  writer.context = &sink;
  writer.write = encode_sink_write;
  writer.max_piece_bytes = 50;
  assert(size > 100);
  assert(emuella_j2k_encoded_write(encoded, &writer, &error) == EMUELLA_J2K_STATUS_WRITER_IO);
  assert(emuella_j2k_error_status(error) == EMUELLA_J2K_STATUS_WRITER_IO);
  emuella_j2k_error_destroy(error);
  assert(sink.length == 100 && sink.largest == 50);

  memset(bytes, 0, size);
  sink.length = 0;
  sink.refuse_at = SIZE_MAX;
  writer.max_piece_bytes = 0;
  assert(emuella_j2k_encoded_write(encoded, &writer, &error) == EMUELLA_J2K_STATUS_OK);
  assert(error == NULL && sink.length == size && memcmp(bytes, expected, size) == 0);

  emuella_j2k_encoded_destroy(encoded);
  free(bytes);
  free(expected);
}

static void test_encode_gray(const char *directory) {
  uint8_t samples[29 * 37];
  for (uint32_t y = 0; y < 29; ++y)
    for (uint32_t x = 0; x < 37; ++x) samples[y * 37 + x] = (uint8_t)encode_sample(0, x, y);
  EmuellaJ2kEncodeComponentV0 component;
  ENCODE_INIT(component);
  component.stride_bytes = 37;
  component.bits_per_sample = 8;
  EmuellaJ2kEncodeImageV0 image;
  ENCODE_INIT(image);
  image.width = 37;
  image.height = 29;
  image.components = &component;
  image.component_count = 1;

  /* Requirements first, before the samples are at hand. */
  EmuellaJ2kError *error = NULL;
  EmuellaJ2kEncodeRequirementsV0 needs;
  assert(emuella_j2k_encode_requirements(&image, NULL, NULL, &needs, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL && needs.struct_size == sizeof(needs));
  assert(needs.component_samples == 29 * 37 && needs.code_blocks > 0 && needs.working_bytes > 0);

  EmuellaJ2kEncoded *encoded = (EmuellaJ2kEncoded *)samples;
  assert(emuella_j2k_encode(&image, NULL, NULL, NULL, NULL, &encoded, &error) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(encoded == NULL && error != NULL);
  emuella_j2k_error_destroy(error);
  component.samples = samples;
  component.sample_bytes = sizeof(samples);

  EmuellaJ2kEncodeControlV0 control;
  ENCODE_INIT(control);
  control.max_working_bytes = 1;
  assert(emuella_j2k_encode(&image, NULL, NULL, &control, NULL, &encoded, &error) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(encoded == NULL && error != NULL);
  emuella_j2k_error_destroy(error);

  assert(emuella_j2k_encode(&image, NULL, NULL, NULL, NULL, &encoded, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL);
  encode_compare(encoded, directory, "encode-gray.bin");
}

static void test_encode_rgba(const char *directory) {
  enum { STRIDE = 4 * 40 + 5 };
  uint8_t samples[32 * STRIDE];
  memset(samples, 0xa5, sizeof(samples));
  for (uint32_t y = 0; y < 32; ++y)
    for (uint32_t x = 0; x < 40; ++x)
      for (uint32_t c = 0; c < 4; ++c)
        samples[y * STRIDE + x * 4 + c] = (uint8_t)encode_sample(c, x, y);
  EmuellaJ2kEncodeComponentV0 components[4];
  for (uint32_t c = 0; c < 4; ++c) {
    ENCODE_INIT(components[c]);
    components[c].samples = samples + c;
    components[c].sample_bytes = sizeof(samples) - c;
    components[c].stride_bytes = STRIDE;
    components[c].step_bytes = 4;
    components[c].bits_per_sample = 8;
  }
  EmuellaJ2kEncodeImageV0 image;
  ENCODE_INIT(image);
  image.width = 40;
  image.height = 32;
  image.components = components;
  image.component_count = ENCODE_COUNT(components);

  EmuellaJ2kEncodeCodingV0 coding;
  ENCODE_INIT(coding);
  coding.decomposition_levels = 2;
  coding.code_block_width_exponent = 4;
  coding.code_block_height_exponent = 5;
  coding.code_block_style =
      EMUELLA_J2K_CODE_BLOCK_BYPASS | EMUELLA_J2K_CODE_BLOCK_SEGMENTATION_SYMBOLS;
  EmuellaJ2kEncodeOptionsV0 options;
  ENCODE_INIT(options);
  options.coding = &coding;
  options.tile_width = 24;
  options.tile_height = 20;
  options.progression = EMUELLA_J2K_PROGRESSION_RPCL;
  options.component_transform = 1;
  options.tile_parts = EMUELLA_J2K_TILE_PARTS_BY_RESOLUTION;

  EmuellaJ2kEncodeVolumeV0 volumes[2];
  memset(volumes, 0, sizeof(volumes));
  volumes[0].progression = EMUELLA_J2K_PROGRESSION_RLCP;
  volumes[0].end_resolution = 2;
  volumes[1].progression = EMUELLA_J2K_PROGRESSION_RPCL;
  volumes[1].end_resolution = 33;
  volumes[0].end_component = volumes[1].end_component = 16384;
  volumes[0].end_layer = volumes[1].end_layer = 65535;
  EmuellaJ2kEncodeTileProgressionV0 tile;
  memset(&tile, 0, sizeof(tile));
  tile.volumes = volumes;
  tile.volume_count = ENCODE_COUNT(volumes);
  tile.tile = 1;
  static const uint8_t text[] = {'C', ' ', 'a', 'n', 'd', ' ', 'C', '+', '+'};
  static const uint8_t binary[] = {0, 1, 2};
  EmuellaJ2kEncodeCommentV0 comments[2];
  memset(comments, 0, sizeof(comments));
  comments[0].data = text;
  comments[0].data_bytes = sizeof(text);
  comments[0].kind = EMUELLA_J2K_COMMENT_LATIN;
  comments[1].data = binary;
  comments[1].data_bytes = sizeof(binary);
  comments[1].kind = EMUELLA_J2K_COMMENT_BINARY;
  static const uint64_t layers[] = {4, 5, 200};
  EmuellaJ2kEncodeMarkersV0 markers;
  ENCODE_INIT(markers);
  markers.tile_progressions = &tile;
  markers.tile_progression_count = 1;
  markers.comments = comments;
  markers.comment_count = ENCODE_COUNT(comments);
  markers.layers = EMUELLA_J2K_LAYERS_PASSES;
  markers.layer_values = layers;
  markers.layer_count = ENCODE_COUNT(layers);
  markers.start_of_packet = 1;
  markers.end_of_packet_header = 1;
  markers.tile_part_lengths = 1;
  markers.packet_lengths = 1;
  EmuellaJ2kEncodeControlV0 control;
  ENCODE_INIT(control);
  control.max_threads = 2;

  EmuellaJ2kSampleFormatV0 formats[4];
  EmuellaJ2kFileChannelDefinitionV0 channels[4];
  for (uint16_t c = 0; c < 4; ++c) {
    formats[c].bits_per_sample = 8;
    formats[c].is_signed = 0;
    channels[c].channel = c;
    channels[c].kind = EMUELLA_J2K_CHANNEL_KIND_COLOR;
    channels[c].association = (uint16_t)(c + 1);
  }
  channels[3].kind = EMUELLA_J2K_CHANNEL_KIND_OPACITY;
  channels[3].association = EMUELLA_J2K_CHANNEL_ASSOCIATION_IMAGE;
  EmuellaJ2kFileImageHeaderV0 header;
  ENCODE_INIT(header);
  header.width = 40;
  header.height = 32;
  header.components = formats;
  header.component_count = ENCODE_COUNT(formats);
  static const char xml[] = "<a/>";
  static const char seven[] = "seven";
  static const char url[] = "https://example.invalid/";
  static const char none[] = "none";
  uint8_t ids[32];
  memset(ids, 7, 16);
  memset(ids + 16, 9, 16);
  EmuellaJ2kFileMetadataV0 metadata[4];
  memset(metadata, 0, sizeof(metadata));
  metadata[0].kind = EMUELLA_J2K_METADATA_XML;
  metadata[0].data = (const uint8_t *)xml;
  metadata[0].data_bytes = sizeof(xml) - 1;
  metadata[1].kind = EMUELLA_J2K_METADATA_UUID;
  metadata[1].data = (const uint8_t *)seven;
  metadata[1].data_bytes = sizeof(seven) - 1;
  metadata[1].ids = ids;
  metadata[1].id_count = 1;
  metadata[2].kind = EMUELLA_J2K_METADATA_UUID_INFO;
  metadata[2].data = (const uint8_t *)url;
  metadata[2].data_bytes = sizeof(url) - 1;
  metadata[2].ids = ids;
  metadata[2].id_count = 2;
  metadata[3].kind = EMUELLA_J2K_METADATA_INTELLECTUAL_PROPERTY;
  metadata[3].data = (const uint8_t *)none;
  metadata[3].data_bytes = sizeof(none) - 1;
  EmuellaJ2kFileOptionsV0 file;
  ENCODE_INIT(file);
  file.format = EMUELLA_J2K_FORMAT_JP2;
  file.color = EMUELLA_J2K_FILE_COLOR_SRGB;
  file.header = &header;
  file.channels = channels;
  file.channel_count = ENCODE_COUNT(channels);
  file.metadata = metadata;
  file.metadata_count = ENCODE_COUNT(metadata);
  file.has_capture_resolution = 1;
  file.capture.vertical_numerator = 300;
  file.capture.vertical_denominator = 254;
  file.capture.vertical_exponent = 4;
  file.capture.horizontal_numerator = 600;
  file.capture.horizontal_denominator = 254;
  file.capture.horizontal_exponent = 4;
  file.has_display_resolution = 1;
  file.display.vertical_numerator = 72;
  file.display.vertical_denominator = 1;
  file.display.vertical_exponent = -1;
  file.display.horizontal_numerator = 96;
  file.display.horizontal_denominator = 1;
  file.display.horizontal_exponent = 2;

  EmuellaJ2kEncoded *encoded = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_encode(&image, &options, &markers, &control, &file, &encoded, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL);
  encode_compare(encoded, directory, "encode-rgba.bin");

  /* A file that contradicts its image is refused and publishes nothing. */
  header.width = 41;
  encoded = (EmuellaJ2kEncoded *)samples;
  assert(emuella_j2k_encode(&image, &options, &markers, &control, &file, &encoded, &error) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(encoded == NULL && error != NULL);
  emuella_j2k_error_destroy(error);
}

static void encode_signed_plane(uint8_t *samples, uint32_t c, uint32_t width, uint32_t height) {
  for (uint32_t y = 0; y < height; ++y)
    for (uint32_t x = 0; x < width; ++x) {
      uint32_t value = encode_sample(c, x, y) - 300;
      *samples++ = (uint8_t)(value >> 8);
      *samples++ = (uint8_t)value;
    }
}

static void test_encode_ht(const char *directory) {
  uint8_t wide[2 * 31 * 23], narrow[2 * 16 * 23];
  encode_signed_plane(wide, 0, 31, 23);
  encode_signed_plane(narrow, 1, 16, 23);
  EmuellaJ2kPrecinctV0 precincts[2];
  precincts[0].width_exponent = precincts[0].height_exponent = 4;
  precincts[1].width_exponent = 5;
  precincts[1].height_exponent = 6;
  EmuellaJ2kEncodeCodingV0 coding, own;
  ENCODE_INIT(coding);
  coding.decomposition_levels = 3;
  coding.code_block_width_exponent = coding.code_block_height_exponent = 6;
  coding.block_coder = EMUELLA_J2K_BLOCK_CODER_HIGH_THROUGHPUT;
  coding.ht_passes = EMUELLA_J2K_HT_PASSES_REFINEMENT;
  own = coding;
  own.decomposition_levels = 1;
  own.precincts = precincts;
  own.precinct_count = 2;
  EmuellaJ2kEncodeStepV0 derived, steps[4];
  memset(&derived, 0, sizeof(derived));
  memset(steps, 0, sizeof(steps));
  derived.exponent = 14;
  derived.mantissa = 100;
  steps[0].exponent = steps[1].exponent = steps[2].exponent = 13;
  steps[1].mantissa = 40;
  steps[2].mantissa = 80;
  steps[3].exponent = 12;
  steps[3].mantissa = 2047;
  EmuellaJ2kEncodeComponentV0 components[2];
  for (uint32_t c = 0; c < 2; ++c) {
    ENCODE_INIT(components[c]);
    components[c].bits_per_sample = 12;
    components[c].is_signed = 1;
    components[c].big_endian = 1;
  }
  components[0].samples = wide;
  components[0].sample_bytes = sizeof(wide);
  components[0].stride_bytes = 62;
  components[0].quantization = EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED;
  components[0].steps = &derived;
  components[0].step_count = 1;
  components[0].has_guard_bits = 1;
  components[0].guard_bits = 3;
  components[1].samples = narrow;
  components[1].sample_bytes = sizeof(narrow);
  components[1].stride_bytes = 32;
  components[1].horizontal_separation = 2;
  components[1].vertical_separation = 1;
  components[1].quantization = EMUELLA_J2K_QUANTIZATION_SCALAR_EXPOUNDED;
  components[1].steps = steps;
  components[1].step_count = ENCODE_COUNT(steps);
  components[1].coding = &own;
  EmuellaJ2kEncodeImageV0 image;
  ENCODE_INIT(image);
  image.width = 31;
  image.height = 23;
  image.components = components;
  image.component_count = ENCODE_COUNT(components);
  EmuellaJ2kEncodeOptionsV0 options;
  ENCODE_INIT(options);
  options.coding = &coding;
  EmuellaJ2kFileOptionsV0 file;
  ENCODE_INIT(file);
  file.format = EMUELLA_J2K_FORMAT_JPH;
  file.color = EMUELLA_J2K_FILE_COLOR_UNSPECIFIED;
  EmuellaJ2kEncoded *encoded = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_encode(&image, &options, NULL, NULL, &file, &encoded, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL);
  encode_compare(encoded, directory, "encode-ht.bin");

  /* A sample that its precision cannot hold is refused, not clamped. */
  wide[0] = 0x40;
  assert(emuella_j2k_encode(&image, &options, NULL, NULL, &file, &encoded, &error) ==
         EMUELLA_J2K_STATUS_INVALID_INPUT);
  assert(encoded == NULL && error != NULL);
  emuella_j2k_error_destroy(error);
}

static void test_encode_palette(const char *directory) {
  uint8_t samples[64];
  for (uint32_t y = 0; y < 8; ++y)
    for (uint32_t x = 0; x < 8; ++x) samples[y * 8 + x] = encode_sample(0, x, y) & 3;
  EmuellaJ2kEncodeComponentV0 component;
  ENCODE_INIT(component);
  component.samples = samples;
  component.sample_bytes = sizeof(samples);
  component.stride_bytes = 8;
  component.bits_per_sample = 2;
  EmuellaJ2kEncodeImageV0 image;
  ENCODE_INIT(image);
  image.width = image.height = 8;
  image.components = &component;
  image.component_count = 1;
  EmuellaJ2kSampleFormatV0 columns[3];
  EmuellaJ2kFileChannelSourceV0 channels[3];
  memset(channels, 0, sizeof(channels));
  for (uint16_t c = 0; c < 3; ++c) {
    columns[c].bits_per_sample = 8;
    columns[c].is_signed = 0;
    channels[c].kind = EMUELLA_J2K_CHANNEL_SOURCE_PALETTE;
    channels[c].column = c;
  }
  static const int64_t values[] = {0, 1, 2, 60, 70, 80, 120, 130, 140, 255, 254, 253};
  EmuellaJ2kFilePaletteV0 palette;
  ENCODE_INIT(palette);
  palette.columns = columns;
  palette.column_count = ENCODE_COUNT(columns);
  palette.values = values;
  palette.value_count = ENCODE_COUNT(values);
  palette.channels = channels;
  palette.channel_count = ENCODE_COUNT(channels);
  EmuellaJ2kFileOptionsV0 file;
  ENCODE_INIT(file);
  file.format = EMUELLA_J2K_FORMAT_JP2;
  file.color = EMUELLA_J2K_FILE_COLOR_SRGB;
  file.palette = &palette;
  EmuellaJ2kEncoded *encoded = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_encode(&image, NULL, NULL, NULL, &file, &encoded, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL);
  encode_compare(encoded, directory, "encode-palette.bin");
}

static void test_encode_wrap(const char *directory) {
  size_t length = 0;
  uint8_t *codestream = general_read_file(directory, "encode-gray.bin", &length);
  EmuellaJ2kFileOptionsV0 file;
  ENCODE_INIT(file);
  file.format = EMUELLA_J2K_FORMAT_JP2;
  file.color = EMUELLA_J2K_FILE_COLOR_GRAYSCALE;
  EmuellaJ2kEncoded *encoded = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_wrap_codestream(codestream, length, &file, &encoded, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL);
  encode_compare(encoded, directory, "encode-wrapped.bin");
  assert(emuella_j2k_wrap_codestream(codestream, length - 1, &file, &encoded, &error) ==
         EMUELLA_J2K_STATUS_INVALID_INPUT);
  assert(encoded == NULL && error != NULL);
  emuella_j2k_error_destroy(error);
  free(codestream);
}

static void test_encode_regions(const char *directory) {
  uint8_t samples[2][29 * 37];
  uint8_t mask[29 * 40];
  for (uint32_t y = 0; y < 29; ++y)
    for (uint32_t x = 0; x < 37; ++x) {
      for (uint32_t c = 0; c < 2; ++c) samples[c][y * 37 + x] = (uint8_t)encode_sample(c, x, y);
      mask[y * 40 + x] = x > y;
    }
  EmuellaJ2kEncodeComponentV0 components[2];
  for (uint32_t c = 0; c < 2; ++c) {
    ENCODE_INIT(components[c]);
    components[c].samples = samples[c];
    components[c].sample_bytes = sizeof(samples[c]);
    components[c].stride_bytes = 37;
    components[c].bits_per_sample = 8;
  }
  components[0].region = EMUELLA_J2K_REGION_RECTANGLE;
  components[0].region_x = 5;
  components[0].region_y = 6;
  components[0].region_width = 12;
  components[0].region_height = 7;
  components[1].region = EMUELLA_J2K_REGION_MASK;
  components[1].region_mask = mask;
  components[1].region_mask_bytes = sizeof(mask);
  components[1].region_mask_stride_bytes = 40;
  EmuellaJ2kEncodeImageV0 image;
  ENCODE_INIT(image);
  image.width = 37;
  image.height = 29;
  image.components = components;
  image.component_count = 2;

  /* The same call, but asked to stop. */
  EmuellaJ2kCancel *cancel = NULL;
  EmuellaJ2kEncoded *encoded = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_cancel_create(&cancel, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(emuella_j2k_cancel_request(cancel) == EMUELLA_J2K_STATUS_OK);
  assert(emuella_j2k_encode_cancellable(&image, NULL, NULL, NULL, NULL, cancel, &encoded,
                                        &error) == EMUELLA_J2K_STATUS_CANCELLED);
  assert(encoded == NULL && error != NULL);
  emuella_j2k_error_destroy(error);
  error = NULL;
  assert(emuella_j2k_cancel_reset(cancel) == EMUELLA_J2K_STATUS_OK);
  assert(emuella_j2k_encode_cancellable(&image, NULL, NULL, NULL, NULL, cancel, &encoded,
                                        &error) == EMUELLA_J2K_STATUS_OK);
  assert(error == NULL);
  emuella_j2k_cancel_destroy(cancel);
  encode_compare(encoded, directory, "encode-regions.bin");
}

static void test_encode_cinema(const char *directory) {
  uint8_t samples[3][2 * 50 * 80];
  EmuellaJ2kEncodeComponentV0 components[3];
  for (uint32_t c = 0; c < 3; ++c) {
    for (uint32_t y = 0; y < 50; ++y)
      for (uint32_t x = 0; x < 80; ++x) {
        uint32_t value = encode_sample(c, x, y);
        samples[c][2 * (y * 80 + x)] = (uint8_t)value;
        samples[c][2 * (y * 80 + x) + 1] = (uint8_t)(value >> 8);
      }
    ENCODE_INIT(components[c]);
    components[c].samples = samples[c];
    components[c].sample_bytes = sizeof(samples[c]);
    components[c].stride_bytes = 160;
    components[c].bits_per_sample = 12;
  }
  EmuellaJ2kEncodeImageV0 image;
  ENCODE_INIT(image);
  image.width = 80;
  image.height = 50;
  image.components = components;
  image.component_count = 3;
  static const EmuellaJ2kPrecinctV0 precincts[3] = {{7, 7}, {8, 8}, {8, 8}};
  EmuellaJ2kEncodeCodingV0 coding;
  ENCODE_INIT(coding);
  coding.decomposition_levels = 2;
  coding.code_block_width_exponent = 5;
  coding.code_block_height_exponent = 5;
  coding.precincts = precincts;
  coding.precinct_count = 3;
  EmuellaJ2kEncodeOptionsV0 options;
  ENCODE_INIT(options);
  options.coding = &coding;
  options.progression = EMUELLA_J2K_PROGRESSION_CPRL;
  options.tile_parts = EMUELLA_J2K_TILE_PARTS_BY_COMPONENT;
  options.profile = EMUELLA_J2K_PROFILE_CINEMA_2K;
  options.frame_rate_frames = 24;
  options.frame_rate_seconds = 1;
  EmuellaJ2kEncodeMarkersV0 markers;
  ENCODE_INIT(markers);
  markers.tile_part_lengths = 1;
  EmuellaJ2kEncoded *encoded = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_encode(&image, &options, &markers, NULL, NULL, &encoded, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL);
  encode_compare(encoded, directory, "encode-cinema.bin");
}

static void test_encode_step(void) {
  EmuellaJ2kEncodeStepV0 step = {1, 1, 1};
  assert(emuella_j2k_encode_step_derived_for_size(0.5, 8, 5, &step, NULL) ==
         EMUELLA_J2K_STATUS_OK);
  assert(step.exponent == 13 && step.reserved_byte == 0 && step.mantissa == 0);
  assert(emuella_j2k_encode_step_derived_for_size(1e9, 8, 5, &step, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(step.exponent == 0 && step.mantissa == 0);
}

static void test_encode(const char *directory) {
  test_encode_step();
  test_encode_gray(directory);
  test_encode_rgba(directory);
  test_encode_ht(directory);
  test_encode_palette(directory);
  test_encode_wrap(directory);
  test_encode_regions(directory);
  test_encode_cinema(directory);
  emuella_j2k_encoded_destroy(NULL);
}
