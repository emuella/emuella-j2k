/* Project-authored native journey over the JP2 and JPH fixtures. The fixture
 * generator writes each file and, for every case below, an expectation of
 * status, feature, colour model and output component count, with the Rust
 * facade's packed planes when the case decodes. CONTAINER_FIXTURES and
 * CONTAINER_CASES mirror container_fixtures.rs, in the same order. */

ASSERT_LAYOUT(EmuellaJ2kContainerFileTypeV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kContainerFileTypeV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kContainerFileTypeV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kContainerFileTypeV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kContainerFileTypeV0, compatible_brand_count, 16);
ASSERT_OFFSET(EmuellaJ2kContainerFileTypeV0, brand, 24);
ASSERT_OFFSET(EmuellaJ2kContainerFileTypeV0, reserved_bytes, 28);

struct ContainerFixture {
  const char *name;
  const char *extension;
  uint8_t rendered_model;
};

static const struct ContainerFixture CONTAINER_FIXTURES[] = {
    {"container-grey", "jp2", EMUELLA_J2K_COLOR_MODEL_GRAYSCALE},
    {"container-rgb", "jp2", EMUELLA_J2K_COLOR_MODEL_RGB},
    {"container-palette", "jp2", EMUELLA_J2K_COLOR_MODEL_RGB},
    {"container-alpha", "jp2", EMUELLA_J2K_COLOR_MODEL_RGBA},
    {"container-premultiplied", "jp2", EMUELLA_J2K_COLOR_MODEL_RGBA_PREMULTIPLIED},
    {"container-jph", "jph", EMUELLA_J2K_COLOR_MODEL_RGB},
    {"container-icc", "jp2", EMUELLA_J2K_COLOR_MODEL_UNKNOWN},
    {"container-code-points", "jph", EMUELLA_J2K_COLOR_MODEL_RGB},
    {"container-sycc", "jp2", EMUELLA_J2K_COLOR_MODEL_RGB},
};

struct ContainerCase {
  uint8_t mode;
  uint8_t window;
  uint32_t x, y, width, height;
  uint8_t discard_levels;
  uint16_t component_count;
  uint16_t max_quality_layers;
  uint8_t component_domain;
  uint32_t max_threads;
};

static const struct ContainerCase CONTAINER_CASES[] = {
    {EMUELLA_J2K_DECODE_MODE_RENDERED, EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 0, 0, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_DECODE_MODE_RENDERED, EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 0, 0, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 4},
    {EMUELLA_J2K_DECODE_MODE_COMPONENTS, EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 0, 0, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_DECODE_MODE_COMPONENTS, EMUELLA_J2K_WINDOW_REGION, 1, 2, 9, 4, 1, 1, 1, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_DECODE_MODE_COMPONENTS, EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 1, 0, EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM, 0},
    {EMUELLA_J2K_DECODE_MODE_RENDERED, EMUELLA_J2K_WINDOW_REGION, 1, 2, 9, 4, 0, 0, 0, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_DECODE_MODE_RENDERED, EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 0, 1, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_DECODE_MODE_RENDERED, EMUELLA_J2K_WINDOW_REGION, 1, 2, 9, 4, 1, 0, 0, EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
};

static EmuellaJ2kContainerDecodeRequestV0 container_request(const struct ContainerCase *container) {
  EmuellaJ2kContainerDecodeRequestV0 request;
  memset(&request, 0, sizeof(request));
  request.struct_size = sizeof(request);
  request.abi_version = EMUELLA_J2K_ABI_VERSION;
  request.mode = container->mode;
  request.window = container->window;
  request.x = container->x;
  request.y = container->y;
  request.width = container->width;
  request.height = container->height;
  request.discard_levels = container->discard_levels;
  /* Every selecting case selects component zero only. */
  request.component_count = container->component_count;
  request.max_quality_layers = container->max_quality_layers;
  request.component_domain = container->component_domain;
  request.max_threads = container->max_threads;
  return request;
}

static uint8_t container_take_feature(EmuellaJ2kError *error, EmuellaJ2kStatus status) {
  uint8_t feature = 0xee;
  assert(error != NULL);
  assert(emuella_j2k_error_status(error) == status);
  assert(emuella_j2k_error_unsupported_feature(error, &feature) == EMUELLA_J2K_STATUS_OK);
  emuella_j2k_error_destroy(error);
  return feature;
}

static void test_container_case(const EmuellaJ2kContainerDecoder *decoder, const char *directory,
                                const char *name, unsigned case_index) {
  char file_name[256];
  assert(snprintf(file_name, sizeof(file_name), "%s-%u.expect", name, case_index) > 0);
  size_t expect_length = 0;
  uint8_t *expect = general_read_file(directory, file_name, &expect_length);
  assert(expect_length == 4);
  EmuellaJ2kContainerDecodeRequestV0 request = container_request(&CONTAINER_CASES[case_index]);
  EmuellaJ2kImage *image = (EmuellaJ2kImage *)expect;
  EmuellaJ2kError *error = NULL;
  EmuellaJ2kInspection *inspection = (EmuellaJ2kInspection *)expect;
  int rendered = request.mode == EMUELLA_J2K_DECODE_MODE_RENDERED;
  int crop = rendered && request.window == EMUELLA_J2K_WINDOW_REGION && strcmp(name, "container-sycc") == 0;
  if (crop)
    assert(expect[0] == EMUELLA_J2K_STATUS_OK && expect[2] == EMUELLA_J2K_COLOR_MODEL_RGB && expect[3] == 3);
  EmuellaJ2kStatus described = rendered
      ? emuella_j2k_container_decoder_describe_rendered(decoder, &request, NULL, &inspection, &error)
      : emuella_j2k_container_decoder_describe(decoder, &request, &inspection, &error);
  assert(described == expect[0]);
  if (described != EMUELLA_J2K_STATUS_OK) {
    assert(inspection == NULL && container_take_feature(error, described) == expect[1]);
    error = NULL;
  } else {
    assert(error == NULL && inspection != NULL);
  }
  EmuellaJ2kStatus status = emuella_j2k_container_decode(decoder, &request, &image, &error);
  assert(status == expect[0]);
  if (status != EMUELLA_J2K_STATUS_OK) {
    assert(image == NULL);
    assert(container_take_feature(error, status) == expect[1]);
    free(expect);
    return;
  }
  assert(error == NULL && image != NULL);
  uint8_t model = 0xee;
  assert(emuella_j2k_image_color_model(image, &model, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(model == expect[2]);
  EmuellaJ2kImageInfoV0 decoded;
  assert(emuella_j2k_image_info(image, &decoded, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(decoded.component_count == expect[3]);

  uint8_t inspected_model = 0xee;
  assert(emuella_j2k_inspection_color_model(inspection, &inspected_model, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(inspected_model == model);
  EmuellaJ2kImageInfoV0 window;
  assert(emuella_j2k_inspection_image_info(inspection, &window, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(window.width == decoded.width && window.height == decoded.height);
  assert(window.component_count == decoded.component_count);
  if (rendered) {
    /* The component query retains its original refusal. */
    EmuellaJ2kInspection *refused = (EmuellaJ2kInspection *)expect;
    described = emuella_j2k_container_decoder_describe(decoder, &request, &refused, &error);
    assert(described == EMUELLA_J2K_STATUS_UNSUPPORTED && refused == NULL);
    assert(container_take_feature(error, described) == EMUELLA_J2K_FEATURE_COMPONENT_LAYOUT);
  }

  assert(snprintf(file_name, sizeof(file_name), "%s-%u.planes", name, case_index) > 0);
  size_t expected_length = 0;
  uint8_t *expected = general_read_file(directory, file_name, &expected_length);
  size_t offset = 0;
  for (uint16_t index = 0; index < decoded.component_count; ++index) {
    EmuellaJ2kComponentInfoV0 component;
    assert(emuella_j2k_image_component_info_at(image, index, &component, NULL) == EMUELLA_J2K_STATUS_OK);
    EmuellaJ2kComponentInfoV0 inspected;
    assert(emuella_j2k_inspection_component_info(inspection, index, &inspected, NULL) == EMUELLA_J2K_STATUS_OK);
    assert(inspected.source_component == component.source_component);
    assert(inspected.bits_per_sample == component.bits_per_sample && inspected.is_signed == component.is_signed);
    assert(inspected.byte_order == component.byte_order);
    assert(inspected.width == component.width && inspected.height == component.height);
    assert(inspected.x_origin == component.x_origin && inspected.y_origin == component.y_origin);
    assert(inspected.horizontal_separation == component.horizontal_separation);
    assert(inspected.vertical_separation == component.vertical_separation);
    if (rendered) {
      assert(component.source_component == EMUELLA_J2K_SOURCE_COMPONENT_NONE);
      if (crop) {
        assert(inspected.width == (request.discard_levels ? 4u : 9u));
        assert(inspected.height == (request.discard_levels ? 2u : 4u));
        assert(inspected.x_origin == 1 && inspected.y_origin == (request.discard_levels ? 1u : 2u));
        assert(inspected.bits_per_sample == 8 && inspected.is_signed == 0);
      }
      if (model == EMUELLA_J2K_COLOR_MODEL_RGBA || model == EMUELLA_J2K_COLOR_MODEL_RGBA_PREMULTIPLIED)
        assert(inspected.bits_per_sample == (index == 3 ? 12 : 8));
    } else {
      assert(component.source_component == (request.component_count != 0 ? 0 : index));
    }
    size_t row = (size_t)component.width * (size_t)((component.bits_per_sample + 7) / 8);
    size_t stride = row + 3;
    size_t capacity = stride * component.height;
    uint8_t *copied = (uint8_t *)malloc(capacity);
    assert(copied != NULL);
    memset(copied, 0xa5, capacity);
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
  emuella_j2k_inspection_destroy(inspection);
  emuella_j2k_image_destroy(image);
  free(expect);
}

static void test_container_fixture(const char *directory, const struct ContainerFixture *fixture,
                                   int explicit_options) {
  char file_name[256];
  assert(snprintf(file_name, sizeof(file_name), "%s.%s", fixture->name, fixture->extension) > 0);
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, file_name, &length);
  struct MultiSourceContext context = {bytes, length};
  EmuellaJ2kSourceV0 source = {sizeof(source), EMUELLA_J2K_ABI_VERSION, 0,
                               (uint64_t)length, &context, multi_read_at};
  EmuellaJ2kContainerOptionsV0 options = {sizeof(options), EMUELLA_J2K_ABI_VERSION, 0, 1024 * 1024};
  EmuellaJ2kContainerDecoder *decoder = NULL;
  assert(emuella_j2k_container_decoder_create(&source, explicit_options ? &options : NULL,
                                              &decoder, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(decoder != NULL);
  if (strcmp(fixture->name, "container-sycc") == 0 && !explicit_options) {
    EmuellaJ2kContainerDecoder *positioned = NULL;
    assert(emuella_j2k_container_decoder_create_positioned(&source, NULL, NULL, &positioned, NULL) ==
           EMUELLA_J2K_STATUS_OK);
    test_container_case(positioned, directory, fixture->name, 5);
    test_container_case(positioned, directory, fixture->name, 7);
    emuella_j2k_container_decoder_destroy(positioned);
  }
  /* The decoder keeps its own copy: the source buffer is no longer needed. */
  memset(bytes, 0, length);
  free(bytes);

  EmuellaJ2kContainerInfoV0 info;
  assert(emuella_j2k_container_decoder_info(decoder, &info, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(info.struct_size == sizeof(info) && info.abi_version == EMUELLA_J2K_ABI_VERSION);
  assert(info.format == (strcmp(fixture->extension, "jph") == 0 ? EMUELLA_J2K_FORMAT_JPH
                                                               : EMUELLA_J2K_FORMAT_JP2));
  assert(info.codestream_count == 1);
  EmuellaJ2kContainerFileTypeV0 type;
  assert(emuella_j2k_container_decoder_file_type(decoder, &type, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(type.struct_size == sizeof(type) && type.abi_version == EMUELLA_J2K_ABI_VERSION);
  assert(type.reserved == 0 && type.compatible_brand_count == 1);
  assert(memcmp(type.brand, info.format == EMUELLA_J2K_FORMAT_JPH ? "jph " : "jp2 ", 4) == 0);
  uint8_t brand[4];
  assert(emuella_j2k_container_decoder_copy_compatible_brands(decoder, brand, sizeof(brand), NULL) ==
         EMUELLA_J2K_STATUS_OK);
  assert(memcmp(brand, type.brand, sizeof(brand)) == 0);
  EmuellaJ2kRenderedShapeV0 shape;
  EmuellaJ2kError *error = NULL;
  EmuellaJ2kStatus status = emuella_j2k_container_decoder_rendered_shape(decoder, &shape, &error);
  if (fixture->rendered_model == EMUELLA_J2K_COLOR_MODEL_UNKNOWN) {
    /* Malformed restricted ICC: rendering stays refused while components
       decode. */
    assert(info.support == EMUELLA_J2K_SUPPORT_UNSUPPORTED);
    assert(info.unsupported_feature == EMUELLA_J2K_FEATURE_COLOR_MODEL);
    assert(status == EMUELLA_J2K_STATUS_UNSUPPORTED);
    assert(container_take_feature(error, status) == EMUELLA_J2K_FEATURE_COLOR_MODEL);
  } else {
    assert(info.support == EMUELLA_J2K_SUPPORT_SUPPORTED);
    assert(info.unsupported_feature == EMUELLA_J2K_FEATURE_NONE);
    assert(status == EMUELLA_J2K_STATUS_OK && error == NULL);
    assert(shape.color_model == fixture->rendered_model);
    assert(shape.width == 13 && shape.height == 7);
  }
  if (strcmp(fixture->name, "container-grey") == 0) {
    assert(info.has_capture_resolution == 1 && info.has_display_resolution == 1);
    assert(info.capture.vertical_numerator == 300 && info.capture.vertical_denominator == 1);
    assert(info.capture.horizontal_numerator == 254 && info.capture.horizontal_denominator == 2);
    assert(info.capture.vertical_exponent == 2 && info.capture.horizontal_exponent == -1);
    assert(info.display.vertical_numerator == 72 && info.display.vertical_denominator == 5);
    assert(info.display.horizontal_numerator == 96 && info.display.horizontal_denominator == 7);
    assert(info.display.vertical_exponent == 0 && info.display.horizontal_exponent == 3);
  } else {
    assert(info.has_capture_resolution == 0 && info.has_display_resolution == 0);
  }

  for (unsigned case_index = 0; case_index < sizeof(CONTAINER_CASES) / sizeof(CONTAINER_CASES[0]); ++case_index)
    test_container_case(decoder, directory, fixture->name, case_index);

  EmuellaJ2kContainerDecodeRequestV0 request = container_request(&CONTAINER_CASES[2]);
  EmuellaJ2kImage *image = NULL;
  request.mode = 2;
  assert(emuella_j2k_container_decode(decoder, &request, &image, NULL) == EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  request = container_request(&CONTAINER_CASES[0]);
  request.component_domain = EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM;
  assert(emuella_j2k_container_decode(decoder, &request, &image, NULL) == EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  request = container_request(&CONTAINER_CASES[0]);
  request.component_count = 1;
  assert(emuella_j2k_container_decode(decoder, &request, &image, &error) ==
         EMUELLA_J2K_STATUS_UNSUPPORTED);
  assert(image == NULL && container_take_feature(error, EMUELLA_J2K_STATUS_UNSUPPORTED) ==
         EMUELLA_J2K_FEATURE_COMPONENT_LAYOUT);
  request = container_request(&CONTAINER_CASES[2]);
  request.max_output_samples = 1;
  assert(emuella_j2k_container_decode(decoder, &request, &image, NULL) == EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(image == NULL);
  emuella_j2k_container_decoder_destroy(decoder);
  emuella_j2k_container_decoder_destroy(NULL);
}

static void test_container_refusals(const char *directory) {
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "container-rgb.jp2", &length);
  struct MultiSourceContext context = {bytes, length};
  EmuellaJ2kSourceV0 source = {sizeof(source), EMUELLA_J2K_ABI_VERSION, 0,
                               (uint64_t)length, &context, multi_read_at};
  EmuellaJ2kContainerOptionsV0 options = {sizeof(options), EMUELLA_J2K_ABI_VERSION, 0,
                                          (uint64_t)length - 1};
  EmuellaJ2kContainerDecoder *decoder = (EmuellaJ2kContainerDecoder *)bytes;
  EmuellaJ2kError *error = NULL;
  /* A file longer than the ceiling is refused before any read. */
  assert(emuella_j2k_container_decoder_create(&source, &options, &decoder, &error) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(decoder == NULL);
  emuella_j2k_error_destroy(error);
  /* A truncated file fails closed. */
  source.length = (uint64_t)(length / 2);
  context.length = length / 2;
  decoder = (EmuellaJ2kContainerDecoder *)bytes;
  EmuellaJ2kStatus status = emuella_j2k_container_decoder_create(&source, NULL, &decoder, NULL);
  assert(status == EMUELLA_J2K_STATUS_INVALID_INPUT);
  assert(decoder == NULL);
  free(bytes);

  /* A raw codestream belongs to the general decoder. */
  bytes = general_read_file(directory, "general-ht.j2k", &length);
  context.bytes = bytes;
  context.length = length;
  source.length = (uint64_t)length;
  decoder = (EmuellaJ2kContainerDecoder *)bytes;
  assert(emuella_j2k_container_decoder_create(&source, NULL, &decoder, &error) ==
         EMUELLA_J2K_STATUS_UNSUPPORTED);
  assert(decoder == NULL);
  assert(container_take_feature(error, EMUELLA_J2K_STATUS_UNSUPPORTED) == EMUELLA_J2K_FEATURE_INPUT_FORMAT);
  free(bytes);
}

static void test_container(const char *directory) {
  for (unsigned index = 0; index < sizeof(CONTAINER_FIXTURES) / sizeof(CONTAINER_FIXTURES[0]); ++index) {
    test_container_fixture(directory, &CONTAINER_FIXTURES[index], 0);
    test_container_fixture(directory, &CONTAINER_FIXTURES[index], 1);
  }
  test_container_refusals(directory);
}
