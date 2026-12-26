/* Project-authored native journey over the general Part 1 and HTJ2K fixtures.
 * The fixture generator writes each codestream and, for every case below, the
 * Rust facade's packed planes, descriptions and work counters. GENERAL_CASES mirrors
 * GENERAL_CASES in general_fixtures.rs, in the same order. */

ASSERT_LAYOUT(EmuellaJ2kGeneralDecodeWorkV0, 96, 8);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, code_blocks_decoded, 16);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, tier1_coefficients, 24);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, dwt_samples, 32);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, synthesis_coefficients_loaded, 40);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, synthesis_horizontal_values, 48);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, synthesis_vertical_values, 56);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, synthesis_lifting_updates, 64);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, synthesis_output_samples, 72);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, windowed_synthesis_component_tiles, 80);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeWorkV0, full_synthesis_component_tiles, 88);

struct GeneralCase {
  uint8_t window;
  uint32_t x, y, width, height, tile_x, tile_y;
  uint8_t discard_levels;
  uint16_t component_count;
  uint16_t components[2];
  uint16_t max_quality_layers;
  uint8_t component_domain;
  uint32_t max_threads;
};

static const struct GeneralCase GENERAL_CASES[5] = {
    {EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 0, 0, 0, {0, 0}, 0, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_WINDOW_REGION, 2, 3, 11, 9, 0, 0, 1, 2, {2, 0}, 1, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_WINDOW_TILE, 0, 0, 0, 0, 1, 1, 0, 1, {1, 0}, 0, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 0, 0, 0, {0, 0}, 0, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 4},
    {EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 0, 0, 1, {0, 0}, 0, EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM, 0},
};

static uint8_t *general_read_file(const char *directory, const char *name, size_t *length) {
  char path[4096];
  int written = snprintf(path, sizeof(path), "%s/%s", directory, name);
  assert(written > 0 && (size_t)written < sizeof(path));
  FILE *file = fopen(path, "rb");
  assert(file != NULL);
  assert(fseek(file, 0, SEEK_END) == 0);
  long file_length = ftell(file);
  assert(file_length >= 0);
  assert(fseek(file, 0, SEEK_SET) == 0);
  uint8_t *bytes = (uint8_t *)malloc((size_t)file_length + 1);
  assert(bytes != NULL);
  assert(fread(bytes, 1, (size_t)file_length, file) == (size_t)file_length);
  assert(fclose(file) == 0);
  *length = (size_t)file_length;
  return bytes;
}

static EmuellaJ2kGeneralDecodeRequestV0 general_request(const struct GeneralCase *general) {
  EmuellaJ2kGeneralDecodeRequestV0 request;
  memset(&request, 0, sizeof(request));
  request.struct_size = sizeof(request);
  request.abi_version = EMUELLA_J2K_ABI_VERSION;
  request.window = general->window;
  request.x = general->x;
  request.y = general->y;
  request.width = general->width;
  request.height = general->height;
  request.tile_x = general->tile_x;
  request.tile_y = general->tile_y;
  request.discard_levels = general->discard_levels;
  request.component_count = general->component_count;
  for (uint16_t index = 0; index < general->component_count; ++index)
    request.components[index] = general->components[index];
  request.max_quality_layers = general->max_quality_layers;
  request.component_domain = general->component_domain;
  request.max_threads = general->max_threads;
  return request;
}

static void general_assert_refused(const EmuellaJ2kGeneralDecoder *decoder,
                                   const EmuellaJ2kGeneralDecodeRequestV0 *request,
                                   EmuellaJ2kStatus expected) {
  EmuellaJ2kImage *image = (EmuellaJ2kImage *)request;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_general_decode(decoder, request, &image, &error) == expected);
  assert(image == NULL);
  assert(emuella_j2k_error_status(error) == expected);
  emuella_j2k_error_destroy(error);
  EmuellaJ2kGeneralDecodeWorkV0 work;
  memset(&work, 0xa5, sizeof(work));
  const EmuellaJ2kGeneralDecodeWorkV0 before = work;
  image = (EmuellaJ2kImage *)request;
  assert(emuella_j2k_general_decode_with_work(decoder, request, NULL, &image, &work, NULL) == expected);
  assert(image == NULL && memcmp(&work, &before, sizeof(work)) == 0);
  EmuellaJ2kInspection *inspection = NULL;
  if (expected == EMUELLA_J2K_STATUS_INVALID_ARGUMENT) {
    inspection = (EmuellaJ2kInspection *)request;
    assert(emuella_j2k_general_decoder_describe(decoder, request, &inspection, NULL) == expected);
    assert(inspection == NULL);
  }
}

static void test_general_fixture(const char *directory, const char *name, int explicit_options) {
  char file_name[256];
  assert(snprintf(file_name, sizeof(file_name), "%s.j2k", name) > 0);
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, file_name, &length);
  struct MultiSourceContext context = {bytes, length};
  EmuellaJ2kSourceV0 source = {sizeof(source), EMUELLA_J2K_ABI_VERSION, 0,
                               (uint64_t)length, &context, multi_read_at};
  EmuellaJ2kSourceIndexOptionsV0 options = {
      sizeof(options), EMUELLA_J2K_ABI_VERSION, 0, 1024 * 1024, 4096, 4096};
  EmuellaJ2kGeneralDecoder *decoder = NULL;
  assert(emuella_j2k_general_decoder_create(&source, explicit_options ? &options : NULL,
                                            &decoder, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(decoder != NULL);

  for (unsigned case_index = 0; case_index < 5; ++case_index) {
    const struct GeneralCase *general = &GENERAL_CASES[case_index];
    EmuellaJ2kGeneralDecodeRequestV0 request = general_request(general);
    EmuellaJ2kInspection *inspection = NULL;
    EmuellaJ2kImage *image = NULL;
    assert(emuella_j2k_general_decoder_describe(decoder, &request, &inspection, NULL) == EMUELLA_J2K_STATUS_OK);
    assert(snprintf(file_name, sizeof(file_name), "%s-%u.observations", name, case_index) > 0);
    size_t observed_length = 0;
    uint8_t *observations = general_read_file(directory, file_name, &observed_length);
    if (explicit_options) {
      EmuellaJ2kGeneralDecodeWorkV0 report;
      assert(emuella_j2k_general_decode_with_work(decoder, &request, NULL, &image, &report, NULL) ==
             EMUELLA_J2K_STATUS_OK);
      assert(report.struct_size == sizeof(report) && report.abi_version == EMUELLA_J2K_ABI_VERSION);
      assert(report.reserved == 0);
      const uint64_t counters[] = {
          report.code_blocks_decoded, report.tier1_coefficients, report.dwt_samples,
          report.synthesis_coefficients_loaded, report.synthesis_horizontal_values,
          report.synthesis_vertical_values, report.synthesis_lifting_updates,
          report.synthesis_output_samples, report.windowed_synthesis_component_tiles,
          report.full_synthesis_component_tiles};
      assert(observed_length >= sizeof(counters));
      assert(memcmp(observations, counters, sizeof(counters)) == 0);
    } else {
      assert(emuella_j2k_general_decode(decoder, &request, &image, NULL) == EMUELLA_J2K_STATUS_OK);
    }
    EmuellaJ2kImageInfoV0 described, decoded;
    assert(emuella_j2k_inspection_image_info(inspection, &described, NULL) == EMUELLA_J2K_STATUS_OK);
    assert(emuella_j2k_image_info(image, &decoded, NULL) == EMUELLA_J2K_STATUS_OK);
    assert(described.width == decoded.width && described.height == decoded.height);
    assert(described.component_count == decoded.component_count);
    assert(described.bits_per_sample == decoded.bits_per_sample);
    assert(described.is_signed == decoded.is_signed && described.byte_order == decoded.byte_order);
    assert(decoded.component_count ==
           (general->component_count != 0 ? general->component_count
                                          : (strcmp(name, "general-part1") == 0 ? 4 : 3)));

    assert(snprintf(file_name, sizeof(file_name), "%s-%u.planes", name, case_index) > 0);
    size_t expected_length = 0;
    uint8_t *expected = general_read_file(directory, file_name, &expected_length);
    size_t offset = 0;
    assert(observed_length == (1u + decoded.component_count) * 10u * sizeof(uint64_t));
    for (uint16_t index = 0; index < decoded.component_count; ++index) {
      EmuellaJ2kComponentInfoV0 inspected, component;
      assert(emuella_j2k_inspection_component_info(inspection, index, &inspected, NULL) == EMUELLA_J2K_STATUS_OK);
      assert(emuella_j2k_image_component_info_at(image, index, &component, NULL) == EMUELLA_J2K_STATUS_OK);
      const uint64_t fields[] = {
          component.source_component, component.bits_per_sample, component.is_signed,
          component.byte_order, component.horizontal_separation, component.vertical_separation,
          component.width, component.height, component.x_origin, component.y_origin};
      assert(memcmp(observations + (1u + index) * sizeof(fields), fields, sizeof(fields)) == 0);
      assert(component.source_component != EMUELLA_J2K_SOURCE_COMPONENT_NONE);
      assert(inspected.source_component == component.source_component);
      assert(inspected.bits_per_sample == component.bits_per_sample);
      assert(inspected.is_signed == component.is_signed);
      assert(inspected.byte_order == component.byte_order);
      assert(inspected.horizontal_separation == component.horizontal_separation);
      assert(inspected.vertical_separation == component.vertical_separation);
      assert(inspected.width == component.width && inspected.height == component.height);
      assert(inspected.x_origin == component.x_origin && inspected.y_origin == component.y_origin);
      assert(component.source_component ==
             (general->component_count != 0 ? general->components[index] : index));
      assert((component.bits_per_sample > 8) == (component.byte_order != EMUELLA_J2K_ENDIAN_NONE));
      if (case_index == 0 && index == 3) {
        /* The 20-bit signed component sampled at one by three. */
        assert(component.bits_per_sample == 20 && component.is_signed == 1);
        assert(component.horizontal_separation == 1 && component.vertical_separation == 3);
        assert(component.width == 37 && component.height == 10);
      }
      size_t row = (size_t)component.width * (size_t)((component.bits_per_sample + 7) / 8);
      size_t stride = row + 3;
      size_t capacity = stride * component.height;
      uint8_t *copied = (uint8_t *)malloc(capacity);
      assert(copied != NULL);
      memset(copied, 0xa5, capacity);
      assert(emuella_j2k_image_copy_component(image, index, copied, capacity - 4, stride, NULL) ==
             EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
      assert(emuella_j2k_image_copy_component(image, index, copied, capacity, stride, NULL) ==
             EMUELLA_J2K_STATUS_OK);
      assert(offset + row * component.height <= expected_length);
      for (uint32_t y = 0; y < component.height; ++y) {
        assert(memcmp(copied + y * stride, expected + offset + y * row, row) == 0);
        for (size_t pad = row; pad < stride; ++pad)
          assert(copied[y * stride + pad] == 0xa5);
      }
      offset += row * component.height;
      free(copied);
    }
    assert(offset == expected_length);
    free(expected);
    free(observations);
    EmuellaJ2kDecodeWorkV0 work;
    memset(&work, 0x5a, sizeof(work));
    const EmuellaJ2kDecodeWorkV0 before = work;
    assert(emuella_j2k_image_decode_work(image, &work, NULL) == EMUELLA_J2K_STATUS_UNSUPPORTED);
    assert(memcmp(&work, &before, sizeof(work)) == 0);
    emuella_j2k_image_destroy(image);
    emuella_j2k_inspection_destroy(inspection);
  }

  EmuellaJ2kGeneralDecodeRequestV0 request = general_request(&GENERAL_CASES[0]);
  request.reserved = 1;
  general_assert_refused(decoder, &request, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  request = general_request(&GENERAL_CASES[0]);
  request.reserved_word = 1;
  general_assert_refused(decoder, &request, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  request = general_request(&GENERAL_CASES[0]);
  request.window = 3;
  general_assert_refused(decoder, &request, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  request = general_request(&GENERAL_CASES[0]);
  request.tile_x = 1;
  general_assert_refused(decoder, &request, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  request = general_request(&GENERAL_CASES[0]);
  request.component_count = EMUELLA_J2K_GENERAL_COMPONENT_SLOTS + 1;
  general_assert_refused(decoder, &request, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  request = general_request(&GENERAL_CASES[0]);
  request.component_domain = 2;
  general_assert_refused(decoder, &request, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  request = general_request(&GENERAL_CASES[0]);
  request.struct_size = 8;
  general_assert_refused(decoder, &request, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  request = general_request(&GENERAL_CASES[0]);
  request.max_output_samples = 1;
  general_assert_refused(decoder, &request, EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  emuella_j2k_general_decoder_destroy(decoder);
  emuella_j2k_general_decoder_destroy(NULL);

  /* A tile-part running past the declared length fails closed at creation. */
  source.length = (uint64_t)(length / 2);
  context.length = length / 2;
  decoder = (EmuellaJ2kGeneralDecoder *)bytes;
  EmuellaJ2kStatus status = emuella_j2k_general_decoder_create(&source, NULL, &decoder, NULL);
  assert(status == EMUELLA_J2K_STATUS_INVALID_INPUT || status == EMUELLA_J2K_STATUS_SOURCE_IO);
  assert(decoder == NULL);
  free(bytes);
}

static void test_missing_packets(const char *directory) {
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "missing-packets.j2k", &length);
  struct MultiSourceContext context = {bytes, length};
  EmuellaJ2kSourceV0 source = {sizeof(source), EMUELLA_J2K_ABI_VERSION, 0,
                              (uint64_t)length, &context, multi_read_at};
  EmuellaJ2kGeneralDecoder *decoder = NULL;
  assert(emuella_j2k_general_decoder_create(&source, NULL, &decoder, NULL) == EMUELLA_J2K_STATUS_OK);
  EmuellaJ2kGeneralDecodeRequestV0 request = general_request(&GENERAL_CASES[0]);
  EmuellaJ2kImage *image = (EmuellaJ2kImage *)bytes;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_general_decode(decoder, &request, &image, &error) == EMUELLA_J2K_STATUS_INVALID_INPUT);
  assert(image == NULL && emuella_j2k_error_status(error) == EMUELLA_J2K_STATUS_INVALID_INPUT);
  uint8_t feature = 1, allocation_failed = 1;
  assert(emuella_j2k_error_unsupported_feature(error, &feature) == EMUELLA_J2K_STATUS_OK);
  assert(emuella_j2k_error_allocation_failed(error, &allocation_failed) == EMUELLA_J2K_STATUS_OK);
  assert(feature == 0 && allocation_failed == 0);
  char message[256];
  assert(emuella_j2k_error_message_copy(error, (uint8_t *)message, sizeof(message)) == EMUELLA_J2K_STATUS_OK);
  assert(strstr(message, "missing packets") != NULL && strstr(message, "tile 1") != NULL);
  emuella_j2k_error_destroy(error);
  emuella_j2k_general_decoder_destroy(decoder);
  free(bytes);
}

static void test_general(const char *directory) {
  test_missing_packets(directory);
  test_general_fixture(directory, "general-part1", 0);
  test_general_fixture(directory, "general-part1", 1);
  test_general_fixture(directory, "general-ht", 0);
  test_general_fixture(directory, "general-ht", 1);
}
