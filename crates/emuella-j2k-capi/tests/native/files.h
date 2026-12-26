/* Project-authored native journey over the operations on files, cancellation
 * and the structures that grew. file_fixtures.rs writes the described file and
 * what the Rust facade makes of it. */

ASSERT_LAYOUT(EmuellaJ2kBoxLimitsV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kBoxLimitsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kBoxLimitsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kBoxLimitsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kBoxLimitsV0, max_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kBoxLimitsV0, max_boxes, 24);
ASSERT_OFFSET(EmuellaJ2kBoxLimitsV0, reserved_word, 28);
ASSERT_LAYOUT(EmuellaJ2kIccOptionsV0, 24, 8);
ASSERT_OFFSET(EmuellaJ2kIccOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kIccOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kIccOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kIccOptionsV0, any_profile_intent, 16);
ASSERT_OFFSET(EmuellaJ2kIccOptionsV0, black_point_compensation, 17);
ASSERT_OFFSET(EmuellaJ2kIccOptionsV0, reserved_bytes, 18);
ASSERT_LAYOUT(EmuellaJ2kFileMetadataInfoV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kFileMetadataInfoV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kFileMetadataInfoV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kFileMetadataInfoV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kFileMetadataInfoV0, data_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kFileMetadataInfoV0, id_count, 24);
ASSERT_OFFSET(EmuellaJ2kFileMetadataInfoV0, kind, 28);
ASSERT_OFFSET(EmuellaJ2kFileMetadataInfoV0, place, 29);
ASSERT_OFFSET(EmuellaJ2kFileMetadataInfoV0, reserved_bytes, 30);
ASSERT_LAYOUT(EmuellaJ2kFileIccProfileInfoV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kFileIccProfileInfoV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kFileIccProfileInfoV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kFileIccProfileInfoV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kFileIccProfileInfoV0, data_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kFileIccProfileInfoV0, specification, 24);
ASSERT_OFFSET(EmuellaJ2kFileIccProfileInfoV0, color, 28);
ASSERT_OFFSET(EmuellaJ2kFileIccProfileInfoV0, reserved_bytes, 29);

struct FileSource {
  struct MultiSourceContext bytes;
  size_t read;
  /* Requested by the next read, when there is one. */
  const EmuellaJ2kCancel *cancel;
};

/* Every call below decodes on one thread, so the counts need no atomics. */
static EmuellaJ2kStatus file_read_at(void *opaque, uint64_t offset, uint8_t *destination,
                                     size_t length)
#ifdef __cplusplus
    noexcept
#endif
{
  struct FileSource *source = (struct FileSource *)opaque;
  source->read += length;
  if (source->cancel != NULL)
    assert(emuella_j2k_cancel_request(source->cancel) == EMUELLA_J2K_STATUS_OK);
  return multi_read_at(&source->bytes, offset, destination, length);
}

static EmuellaJ2kSourceV0 file_source(struct FileSource *context) {
  EmuellaJ2kSourceV0 source;
  ENCODE_INIT(source);
  source.length = context->bytes.length;
  source.context = context;
  source.read_at = file_read_at;
  return source;
}

/* The status of a decode that must fail, whose error is destroyed. */
static EmuellaJ2kStatus file_decode_refusal(const EmuellaJ2kContainerDecoder *decoder,
                                            const EmuellaJ2kContainerDecodeRequestV0 *request,
                                            const EmuellaJ2kIccOptionsV0 *icc,
                                            const EmuellaJ2kCancel *cancel) {
  EmuellaJ2kImage *image = NULL;
  EmuellaJ2kError *error = NULL;
  EmuellaJ2kStatus status =
      emuella_j2k_container_decode_with(decoder, request, icc, cancel, &image, &error);
  assert(image == NULL && error != NULL);
  emuella_j2k_error_destroy(error);
  return status;
}

static void test_files_positioned(const char *directory) {
  size_t length = 0, expected_length = 0;
  uint8_t *bytes = general_read_file(directory, "described.jph", &length);
  uint8_t *expected = general_read_file(directory, "described.planes", &expected_length);
  struct FileSource context = {{bytes, length}, 0, NULL};
  EmuellaJ2kSourceV0 source = file_source(&context);
  EmuellaJ2kBoxLimitsV0 limits;
  ENCODE_INIT(limits);
  limits.max_boxes = 10;
  EmuellaJ2kContainerDecoder *decoder = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_container_decoder_create_positioned(&source, &limits, NULL, &decoder,
                                                         &error) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(decoder == NULL && error != NULL);
  emuella_j2k_error_destroy(error);
  error = NULL;
  limits.max_boxes = 11;
  context.read = 0;
  assert(emuella_j2k_container_decoder_create_positioned(&source, &limits, NULL, &decoder,
                                                         &error) == EMUELLA_J2K_STATUS_OK);
  assert(decoder != NULL && error == NULL && context.read < length);

  EmuellaJ2kIccOptionsV0 icc;
  ENCODE_INIT(icc);
  icc.any_profile_intent = EMUELLA_J2K_ICC_INTENT_MEDIA_RELATIVE_COLORIMETRIC;
  icc.black_point_compensation = 1;
  EmuellaJ2kRenderedShapeV0 shape;
  assert(emuella_j2k_container_decoder_rendered_shape(decoder, &shape, NULL) ==
         EMUELLA_J2K_STATUS_UNSUPPORTED);
  assert(emuella_j2k_container_decoder_rendered_shape_with(decoder, &icc, &shape, NULL) ==
         EMUELLA_J2K_STATUS_OK);
  assert(shape.width == 24 && shape.height == 20 && shape.output_components == 3);

  EmuellaJ2kContainerDecodeRequestV0 request;
  ENCODE_INIT(request);
  request.mode = EMUELLA_J2K_DECODE_MODE_RENDERED;
  request.max_threads = 1;
  assert(file_decode_refusal(decoder, &request, NULL, NULL) == EMUELLA_J2K_STATUS_UNSUPPORTED);
  EmuellaJ2kCancel *cancel = NULL;
  assert(emuella_j2k_cancel_create(&cancel, &error) == EMUELLA_J2K_STATUS_OK);
  assert(cancel != NULL && error == NULL);
  assert(emuella_j2k_cancel_request(cancel) == EMUELLA_J2K_STATUS_OK);
  assert(file_decode_refusal(decoder, &request, &icc, cancel) == EMUELLA_J2K_STATUS_CANCELLED);
  assert(emuella_j2k_cancel_reset(cancel) == EMUELLA_J2K_STATUS_OK);

  EmuellaJ2kImage *image = NULL;
  assert(emuella_j2k_container_decode_with(decoder, &request, &icc, cancel, &image, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL && expected_length == 3 * 24 * 20);
  for (uint16_t output = 0; output < 3; ++output) {
    uint8_t plane[24 * 20];
    assert(emuella_j2k_image_copy_component(image, output, plane, sizeof(plane), 24, NULL) ==
           EMUELLA_J2K_STATUS_OK);
    assert(memcmp(plane, expected + output * sizeof(plane), sizeof(plane)) == 0);
  }
  emuella_j2k_image_destroy(image);

  /* A region takes the same options, and is cut from the same image. */
  request.window = EMUELLA_J2K_WINDOW_REGION;
  request.x = 5;
  request.y = 3;
  request.width = 8;
  request.height = 9;
  assert(file_decode_refusal(decoder, &request, NULL, NULL) == EMUELLA_J2K_STATUS_UNSUPPORTED);
  image = NULL;
  assert(emuella_j2k_container_decode_with(decoder, &request, &icc, cancel, &image, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL);
  for (uint16_t output = 0; output < 3; ++output) {
    uint8_t plane[8 * 9];
    assert(emuella_j2k_image_copy_component(image, output, plane, sizeof(plane), 8, NULL) ==
           EMUELLA_J2K_STATUS_OK);
    for (size_t row = 0; row < 9; ++row)
      assert(memcmp(plane + row * 8, expected + (output * 20 + 3 + row) * 24 + 5, 8) == 0);
  }
  emuella_j2k_image_destroy(image);

  /* The callback asks its own decode to stop. */
  context.cancel = cancel;
  assert(file_decode_refusal(decoder, &request, &icc, cancel) == EMUELLA_J2K_STATUS_CANCELLED);
  context.cancel = NULL;
  emuella_j2k_cancel_destroy(cancel);
  emuella_j2k_cancel_destroy(NULL);
  emuella_j2k_container_decoder_destroy(decoder);
  free(expected);
  free(bytes);
}

/* A file of boxes that are all alike, of which only the headers can be read. */
struct AlikeSource {
  uint8_t header[16];
  uint64_t size;
};

static EmuellaJ2kStatus alike_read_at(void *opaque, uint64_t offset, uint8_t *destination,
                                      size_t length)
#ifdef __cplusplus
    noexcept
#endif
{
  const struct AlikeSource *source = (const struct AlikeSource *)opaque;
  size_t start = (size_t)(offset % source->size);
  if (start > 16 || length > 16 - start)
    return EMUELLA_J2K_STATUS_SOURCE_IO;
  memcpy(destination, source->header + start, length);
  return EMUELLA_J2K_STATUS_OK;
}

/* The status of opening `boxes` boxes that state `length`, and whether storage
 * was the cause. */
static EmuellaJ2kStatus alike_refusal(uint32_t length, uint64_t size, uint64_t boxes,
                                      uint32_t max_boxes, uint8_t *allocation_failed) {
  struct AlikeSource context = {{0, 0, 0, 0, 'j', 'p', '2', 'h', 0, 0, 0, 0, 0, 0, 0, 0}, size};
  for (int byte = 0; byte < 4; ++byte)
    context.header[byte] = (uint8_t)(length >> (24 - 8 * byte));
  for (int byte = 0; byte < 8; ++byte)
    context.header[8 + byte] = (uint8_t)(size >> (56 - 8 * byte));
  EmuellaJ2kSourceV0 source;
  ENCODE_INIT(source);
  source.length = size * boxes;
  source.context = &context;
  source.read_at = alike_read_at;
  EmuellaJ2kBoxLimitsV0 limits;
  ENCODE_INIT(limits);
  limits.max_bytes = UINT64_MAX;
  limits.max_boxes = max_boxes;
  EmuellaJ2kContainerDecoder *decoder = NULL;
  EmuellaJ2kError *error = NULL;
  EmuellaJ2kStatus status = emuella_j2k_container_decoder_create_positioned(
      &source, &limits, NULL, &decoder, &error);
  assert(decoder == NULL && error != NULL && emuella_j2k_error_status(error) == status);
  uint8_t feature = 0xee;
  assert(emuella_j2k_error_unsupported_feature(error, &feature) == EMUELLA_J2K_STATUS_OK);
  assert(feature == EMUELLA_J2K_FEATURE_NONE);
  assert(emuella_j2k_error_allocation_failed(error, NULL) == EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  *allocation_failed = 0xee;
  assert(emuella_j2k_error_allocation_failed(error, allocation_failed) == EMUELLA_J2K_STATUS_OK);
  emuella_j2k_error_destroy(error);
  return status;
}

/* No machine of 64 bits has an address space of 2^48 bytes to give, so the
 * storage for the contents of the first boxes cannot be had. */
static void test_files_without_storage(void) {
  uint8_t failed = 0xee;
  if (sizeof(size_t) == 8) {
    assert(alike_refusal(0xfffffff8u, 0xfffffff8u, 1u << 16, UINT32_MAX, &failed) ==
           EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
    assert(failed == 1);
  }
  /* A limit, a length that overflows, and one that is damaged. */
  assert(alike_refusal(0xfffffff8u, 0xfffffff8u, 1u << 16, 9, &failed) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(failed == 0);
  assert(alike_refusal(1, UINT64_C(1) << 40, 1, 9, &failed) == EMUELLA_J2K_STATUS_INVALID_INPUT);
  assert(failed == 0);
  assert(alike_refusal(7, UINT64_C(1) << 40, 1, 9, &failed) == EMUELLA_J2K_STATUS_INVALID_INPUT);
  assert(failed == 0);

  /* This library's own copy of a whole file. */
  struct AlikeSource context = {{0}, 1};
  EmuellaJ2kSourceV0 source;
  ENCODE_INIT(source);
  source.length = UINT64_C(1) << 60;
  source.context = &context;
  source.read_at = alike_read_at;
  EmuellaJ2kContainerOptionsV0 options;
  ENCODE_INIT(options);
  options.max_file_bytes = UINT64_MAX;
  EmuellaJ2kContainerDecoder *decoder = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_container_decoder_create(&source, &options, &decoder, &error) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(decoder == NULL && error != NULL);
  assert(emuella_j2k_error_allocation_failed(error, &failed) == EMUELLA_J2K_STATUS_OK);
  assert(failed == (sizeof(size_t) == 8 ? 1 : 0));
  emuella_j2k_error_destroy(error);

  /* And those of a movie and of a JPX file. */
  EmuellaJ2kMj2Movie *movie = NULL;
  error = NULL;
  assert(emuella_j2k_mj2_movie_create_positioned(&source, &options, &movie, &error) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(movie == NULL && error != NULL);
  assert(emuella_j2k_error_allocation_failed(error, &failed) == EMUELLA_J2K_STATUS_OK);
  assert(failed == (sizeof(size_t) == 8 ? 1 : 0));
  emuella_j2k_error_destroy(error);
  EmuellaJ2kJpxFileOptionsV0 jpx_options;
  ENCODE_INIT(jpx_options);
  jpx_options.max_file_bytes = UINT64_MAX;
  EmuellaJ2kJpxFile *jpx = NULL;
  EmuellaJ2kJpxFileInfoV0 info;
  error = NULL;
  assert(emuella_j2k_jpx_file_create_positioned(&source, &jpx_options, &jpx, &info, &error) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(jpx == NULL && error != NULL);
  assert(emuella_j2k_error_allocation_failed(error, &failed) == EMUELLA_J2K_STATUS_OK);
  assert(failed == (sizeof(size_t) == 8 ? 1 : 0));
  emuella_j2k_error_destroy(error);
  assert(emuella_j2k_error_allocation_failed(NULL, &failed) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
}

static void test_files_metadata(const char *directory) {
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "described.jph", &length);
  struct FileSource context = {{bytes, length}, 0, NULL};
  EmuellaJ2kSourceV0 source = file_source(&context);
  EmuellaJ2kFileMetadata *metadata = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_file_metadata_read(&source, NULL, &metadata, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(metadata != NULL && error == NULL);
  /* The handle owns what it read. */
  free(bytes);

  static const struct {
    uint8_t kind;
    uint32_t id_count;
    const char *data;
  } boxes[4] = {
      {EMUELLA_J2K_METADATA_XML, 0, "<a/>"},
      {EMUELLA_J2K_METADATA_UUID, 1, "seven"},
      {EMUELLA_J2K_METADATA_UUID_INFO, 2, "https://example.invalid/"},
      {EMUELLA_J2K_METADATA_INTELLECTUAL_PROPERTY, 0, "none"},
  };
  size_t count = 0;
  assert(emuella_j2k_file_metadata_count(metadata, &count, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(count == 4);
  for (size_t index = 0; index < count; ++index) {
    EmuellaJ2kFileMetadataInfoV0 info;
    uint8_t data[64], ids[32];
    assert(emuella_j2k_file_metadata_info(metadata, index, &info, NULL) == EMUELLA_J2K_STATUS_OK);
    assert(info.struct_size == sizeof(info) && info.kind == boxes[index].kind);
    assert(info.place == EMUELLA_J2K_METADATA_PLACE_FILE);
    assert(info.id_count == boxes[index].id_count);
    assert(info.data_bytes == strlen(boxes[index].data));
    assert(emuella_j2k_file_metadata_copy_data(metadata, index, data, sizeof(data), NULL) ==
           EMUELLA_J2K_STATUS_OK);
    assert(memcmp(data, boxes[index].data, info.data_bytes) == 0);
    assert(emuella_j2k_file_metadata_copy_ids(metadata, index, ids, sizeof(ids), NULL) ==
           EMUELLA_J2K_STATUS_OK);
    for (size_t id = 0; id < info.id_count; ++id)
      assert(ids[id * 16] == (id == 0 ? 7 : 9) && ids[id * 16 + 15] == ids[id * 16]);
  }
  emuella_j2k_file_metadata_destroy(metadata);
  emuella_j2k_file_metadata_destroy(NULL);
}

/* The profile that the described file was written with comes back as it is. */
static void test_files_icc_profiles(const char *directory) {
  size_t length = 0, expected_length = 0;
  uint8_t *bytes = general_read_file(directory, "described.jph", &length);
  uint8_t *expected = general_read_file(directory, "described.icc", &expected_length);
  struct FileSource context = {{bytes, length}, 0, NULL};
  EmuellaJ2kSourceV0 source = file_source(&context);
  EmuellaJ2kFileIccProfiles *profiles = NULL;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_file_icc_profiles_read(&source, NULL, &profiles, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(profiles != NULL && error == NULL);
  free(bytes);

  size_t count = 0;
  assert(emuella_j2k_file_icc_profiles_count(profiles, &count, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(count == 1);
  EmuellaJ2kFileIccProfileInfoV0 info;
  assert(emuella_j2k_file_icc_profiles_info(profiles, 0, &info, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(info.struct_size == sizeof(info) && info.specification == 0);
  assert(info.color == EMUELLA_J2K_FILE_COLOR_ANY_ICC && info.data_bytes == expected_length);
  uint8_t *data = (uint8_t *)malloc(info.data_bytes);
  assert(data != NULL);
  assert(emuella_j2k_file_icc_profiles_copy_data(profiles, 0, data, info.data_bytes - 1, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(emuella_j2k_file_icc_profiles_copy_data(profiles, 0, data, info.data_bytes, NULL) ==
         EMUELLA_J2K_STATUS_OK);
  assert(memcmp(data, expected, expected_length) == 0);
  free(data);
  free(expected);
  emuella_j2k_file_icc_profiles_destroy(profiles);
  emuella_j2k_file_icc_profiles_destroy(NULL);
}

static void test_general_cancellation(const char *directory) {
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "encode-gray.bin", &length);
  struct FileSource context = {{bytes, length}, 0, NULL};
  EmuellaJ2kSourceV0 source = file_source(&context);
  EmuellaJ2kGeneralDecoder *decoder = NULL;
  EmuellaJ2kCancel *cancel = NULL;
  EmuellaJ2kImage *image = NULL;
  assert(emuella_j2k_general_decoder_create(&source, NULL, &decoder, NULL) ==
         EMUELLA_J2K_STATUS_OK);
  assert(emuella_j2k_cancel_create(&cancel, NULL) == EMUELLA_J2K_STATUS_OK);
  EmuellaJ2kGeneralDecodeRequestV0 request;
  ENCODE_INIT(request);
  assert(emuella_j2k_cancel_request(cancel) == EMUELLA_J2K_STATUS_OK);
  assert(emuella_j2k_general_decode_cancellable(decoder, &request, cancel, &image, NULL) ==
         EMUELLA_J2K_STATUS_CANCELLED);
  assert(image == NULL);
  EmuellaJ2kGeneralDecodeWorkV0 report;
  memset(&report, 0x5a, sizeof(report));
  const EmuellaJ2kGeneralDecodeWorkV0 before = report;
  assert(emuella_j2k_general_decode_with_work(decoder, &request, cancel, &image, &report, NULL) ==
         EMUELLA_J2K_STATUS_CANCELLED);
  assert(image == NULL && memcmp(&report, &before, sizeof(report)) == 0);
  assert(emuella_j2k_cancel_reset(cancel) == EMUELLA_J2K_STATUS_OK);
  assert(emuella_j2k_general_decode_with_work(decoder, &request, cancel, &image, &report, NULL) ==
         EMUELLA_J2K_STATUS_OK);
  assert(image != NULL && report.struct_size == sizeof(report));
  emuella_j2k_image_destroy(image);
  assert(emuella_j2k_general_decode_cancellable(decoder, &request, NULL, &image, NULL) ==
         EMUELLA_J2K_STATUS_OK);
  assert(image != NULL);
  emuella_j2k_image_destroy(image);
  emuella_j2k_cancel_destroy(cancel);
  emuella_j2k_general_decoder_destroy(decoder);
  free(bytes);
}

static void test_files(const char *directory) {
  test_files_positioned(directory);
  test_files_without_storage();
  test_files_metadata(directory);
  test_files_icc_profiles(directory);
  test_general_cancellation(directory);
}
