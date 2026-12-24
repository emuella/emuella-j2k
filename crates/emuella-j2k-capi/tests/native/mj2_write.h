/* Project-authored native journey that writes Motion JPEG 2000 files. What
 * follows describes three of the films of mj2_fixtures.rs by hand, and each file
 * must have the bytes of the facade's. */

ASSERT_LAYOUT(EmuellaJ2kMj2WriteOptionsV0, 56, 8);
ASSERT_OFFSET(EmuellaJ2kMj2WriteOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kMj2WriteOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kMj2WriteOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kMj2WriteOptionsV0, creation_time, 16);
ASSERT_OFFSET(EmuellaJ2kMj2WriteOptionsV0, timescale, 24);
ASSERT_OFFSET(EmuellaJ2kMj2WriteOptionsV0, matrix, 28);
ASSERT_OFFSET(EmuellaJ2kMj2WriteOptionsV0, volume, 52);
ASSERT_OFFSET(EmuellaJ2kMj2WriteOptionsV0, has_matrix, 54);
ASSERT_OFFSET(EmuellaJ2kMj2WriteOptionsV0, has_volume, 55);
ASSERT_LAYOUT(EmuellaJ2kMj2TrackOptionsV0, 24, 8);
ASSERT_OFFSET(EmuellaJ2kMj2TrackOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kMj2TrackOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kMj2TrackOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kMj2TrackOptionsV0, alternate_group, 16);
ASSERT_OFFSET(EmuellaJ2kMj2TrackOptionsV0, language, 18);
ASSERT_OFFSET(EmuellaJ2kMj2TrackOptionsV0, disabled, 21);
ASSERT_OFFSET(EmuellaJ2kMj2TrackOptionsV0, not_in_movie, 22);
ASSERT_OFFSET(EmuellaJ2kMj2TrackOptionsV0, reserved_byte, 23);
ASSERT_LAYOUT(EmuellaJ2kMj2VideoOptionsV0, 136, 8);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, file, 16);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, track, 24);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, timescale, 32);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, horizontal_spacing, 36);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, vertical_spacing, 40);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, display_width, 44);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, display_height, 48);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, clean_aperture, 52);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, matrix, 84);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, graphics_mode, 108);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, opcolor, 110);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, layer, 116);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, fields, 118);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, original_format, 119);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, has_graphics_mode, 120);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, has_pixel_aspect_ratio, 121);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, has_clean_aperture, 122);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, has_display_size, 123);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, has_matrix, 124);
ASSERT_OFFSET(EmuellaJ2kMj2VideoOptionsV0, reserved_bytes, 125);
ASSERT_LAYOUT(EmuellaJ2kMj2AudioOptionsV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, track, 16);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, sample_rate, 24);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, channels, 28);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, bits_per_sample, 30);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, balance, 32);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, volume, 34);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, format, 36);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, has_volume, 37);
ASSERT_OFFSET(EmuellaJ2kMj2AudioOptionsV0, reserved_bytes, 38);
ASSERT_LAYOUT(EmuellaJ2kMj2CodestreamV0, 16, 8);
ASSERT_OFFSET(EmuellaJ2kMj2CodestreamV0, data, 0);
ASSERT_OFFSET(EmuellaJ2kMj2CodestreamV0, data_bytes, 8);

/* A file that is being written, and what the facade wrote. */
struct Mj2Writing {
  uint8_t *expected;
  size_t length;
  struct EncodeSink sink;
  EmuellaJ2kWriterV0 writer;
  EmuellaJ2kMj2Writer *file;
};

/* A file as `path` of the facade, with what `options` say. */
static struct Mj2Writing mj2_start(const char *directory, const char *path,
                                   const EmuellaJ2kMj2WriteOptionsV0 *options) {
  struct Mj2Writing one;
  memset(&one, 0, sizeof(one));
  one.expected = general_read_file(directory, path, &one.length);
  one.sink.bytes = (uint8_t *)malloc(one.length);
  assert(one.sink.bytes != NULL);
  one.sink.capacity = one.length;
  one.sink.refuse_at = SIZE_MAX;
  one.sink.refusal = 28;
  ENCODE_INIT(one.writer);
  one.writer.write = encode_sink_write;
  one.writer.max_piece_bytes = 100;
  /* The context is the caller's again after each call, so it may move. */
  one.writer.context = &one.sink;
  JPX_OK(emuella_j2k_mj2_writer_create(&one.writer, options, &one.file, NULL));
  assert(one.file != NULL && one.sink.length > 0);
  one.writer.context = NULL;
  return one;
}

static const EmuellaJ2kWriterV0 *mj2_writer(struct Mj2Writing *one) {
  one->writer.context = &one->sink;
  return &one->writer;
}

/* The file is whole, and what the facade wrote. */
static void mj2_finish(struct Mj2Writing *one) {
  JPX_OK(emuella_j2k_mj2_writer_finish(one->file, mj2_writer(one), NULL));
  assert(one->sink.length == one->length && one->sink.largest <= 100);
  assert(memcmp(one->sink.bytes, one->expected, one->length) == 0);
  assert(emuella_j2k_mj2_writer_finish(one->file, mj2_writer(one), NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  emuella_j2k_mj2_writer_destroy(one->file);
  free(one->sink.bytes);
  free(one->expected);
}

/* Frame `index` of track 1, as the facade wrote it: the contents of each box. */
static void mj2_write_again(struct Mj2Writing *one, uint32_t index) {
  EmuellaJ2kMj2Movie *movie = NULL;
  EmuellaJ2kMj2SampleV0 sample;
  JPX_OK(mj2_open(one->expected, one->length, &movie, NULL));
  JPX_OK(emuella_j2k_mj2_movie_sample(movie, 1, index, 1, &sample, NULL));
  emuella_j2k_mj2_movie_destroy(movie);
  const uint8_t *bytes = one->expected + sample.offset;
  EmuellaJ2kMj2CodestreamV0 streams[2];
  size_t count = 0;
  for (size_t at = 0; at < sample.data_bytes; ++count) {
    size_t length = ((size_t)bytes[at] << 24) | ((size_t)bytes[at + 1] << 16) |
                    ((size_t)bytes[at + 2] << 8) | bytes[at + 3];
    assert(count < 2 && length > 8);
    streams[count].data = bytes + at + 8;
    streams[count].data_bytes = length - 8;
    at += length;
  }
  JPX_OK(emuella_j2k_mj2_writer_write_frame(one->file, mj2_writer(one), 1, streams, count,
                                            sample.duration, NULL));
}

/* The picture `number` of Mj2Still, on one grid or with chroma of half the
 * columns and lines. */
static EmuellaJ2kStatus mj2_encode(struct Mj2Writing *one, uint32_t width, uint32_t height,
                                   uint16_t count, int half, uint32_t number, uint32_t duration,
                                   const EmuellaJ2kCancel *cancel) {
  uint8_t samples[4][64];
  EmuellaJ2kEncodeComponentV0 components[4];
  assert(count <= 4 && width * height <= 64);
  for (uint32_t c = 0; c < count; ++c) {
    uint32_t step = half && c != 0 ? 2 : 1, columns = (width + step - 1) / step;
    uint32_t lines = (height + step - 1) / step;
    for (uint32_t y = 0; y < lines; ++y)
      for (uint32_t x = 0; x < columns; ++x)
        samples[c][y * columns + x] =
            (uint8_t)(c * 71 + number * 37 + x * 19 + y * 43 + x * y);
    ENCODE_INIT(components[c]);
    components[c].samples = samples[c];
    components[c].sample_bytes = columns * lines;
    components[c].stride_bytes = columns;
    components[c].bits_per_sample = 8;
    components[c].horizontal_separation = (uint8_t)step;
    components[c].vertical_separation = (uint8_t)step;
  }
  EmuellaJ2kEncodeImageV0 image;
  ENCODE_INIT(image);
  image.width = width;
  image.height = height;
  image.components = components;
  image.component_count = count;
  EmuellaJ2kEncodeCodingV0 coding;
  ENCODE_INIT(coding);
  coding.decomposition_levels = 1;
  coding.code_block_width_exponent = 6;
  coding.code_block_height_exponent = 6;
  EmuellaJ2kEncodeOptionsV0 options;
  ENCODE_INIT(options);
  options.coding = &coding;
  return emuella_j2k_mj2_writer_encode_frame(one->file, mj2_writer(one), 1, &image, &options,
                                             NULL, NULL, cancel, duration, NULL);
}

static void mj2_sound(struct Mj2Writing *one, uint32_t track, size_t count) {
  uint8_t samples[24];
  assert(count <= sizeof(samples));
  for (size_t index = 0; index < count; ++index)
    samples[index] = (uint8_t)(index * 53);
  JPX_OK(emuella_j2k_mj2_writer_write_audio(one->file, mj2_writer(one), track, samples, count,
                                            NULL));
}

static void mj2_video(EmuellaJ2kMj2VideoOptionsV0 *video, EmuellaJ2kFileOptionsV0 *file,
                      uint8_t color) {
  memset(file, 0, sizeof(*file));
  file->struct_size = sizeof(*file);
  file->abi_version = EMUELLA_J2K_ABI_VERSION;
  file->format = EMUELLA_J2K_FORMAT_JP2;
  file->color = color;
  memset(video, 0, sizeof(*video));
  video->struct_size = sizeof(*video);
  video->abi_version = EMUELLA_J2K_ABI_VERSION;
  video->file = file;
  video->timescale = 25000;
}

static void test_mj2_write_plain(const char *directory) {
  EmuellaJ2kMj2WriteOptionsV0 options;
  ENCODE_INIT(options);
  options.timescale = 1000;
  struct Mj2Writing one = mj2_start(directory, "mj2-plain.mj2", &options);
  EmuellaJ2kFileOptionsV0 file;
  EmuellaJ2kMj2VideoOptionsV0 video;
  mj2_video(&video, &file, EMUELLA_J2K_FILE_COLOR_GRAYSCALE);
  uint32_t track = 0;

  /* A refusal leaves the file as it was. */
  size_t before = one.sink.length;
  video.display_width = 1 << 16;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_mj2_writer_add_video_track(one.file, &video, &track, &error) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  char message[128];
  jpx_message(error, message, sizeof(message));
  assert(strstr(message, "has_display_size") != NULL && track == 0);
  video.display_width = 0;
  JPX_OK(emuella_j2k_mj2_writer_add_video_track(one.file, &video, &track, NULL));
  assert(track == 1);
  assert(emuella_j2k_mj2_writer_finish(one.file, mj2_writer(&one), NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  EmuellaJ2kCancel *cancel = NULL;
  JPX_OK(emuella_j2k_cancel_create(&cancel, NULL));
  JPX_OK(emuella_j2k_cancel_request(cancel));
  assert(mj2_encode(&one, 7, 5, 1, 0, 1, 1000, cancel) == EMUELLA_J2K_STATUS_CANCELLED);
  JPX_OK(emuella_j2k_cancel_reset(cancel));
  assert(one.sink.length == before);

  JPX_OK(mj2_encode(&one, 7, 5, 1, 0, 1, 1000, cancel));
  emuella_j2k_cancel_destroy(cancel);
  mj2_write_again(&one, 1);
  mj2_write_again(&one, 2);
  mj2_finish(&one);

  /* A writer that fails ends the file. */
  one = mj2_start(directory, "mj2-plain.mj2", &options);
  JPX_OK(emuella_j2k_mj2_writer_add_video_track(one.file, &video, &track, NULL));
  one.sink.refuse_at = one.sink.length;
  assert(mj2_encode(&one, 7, 5, 1, 0, 1, 1000, NULL) == EMUELLA_J2K_STATUS_WRITER_IO);
  one.sink.refuse_at = SIZE_MAX;
  assert(mj2_encode(&one, 7, 5, 1, 0, 1, 1000, NULL) == EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  emuella_j2k_mj2_writer_destroy(one.file);
  emuella_j2k_mj2_writer_destroy(NULL);
  free(one.sink.bytes);
  free(one.expected);
}

/* Every option. */
static void test_mj2_write_described(const char *directory) {
  EmuellaJ2kMj2WriteOptionsV0 options;
  ENCODE_INIT(options);
  options.creation_time = UINT64_C(0x123456789);
  options.timescale = 600;
  options.has_matrix = 1;
  options.matrix.a = 0x18000;
  options.matrix.d = 0x8000;
  options.matrix.tx = 7;
  options.has_volume = 1;
  options.volume = 0x90;
  struct Mj2Writing one = mj2_start(directory, "mj2-described.mj2", &options);

  EmuellaJ2kFileOptionsV0 file;
  EmuellaJ2kMj2VideoOptionsV0 video;
  mj2_video(&video, &file, EMUELLA_J2K_FILE_COLOR_SRGB);
  EmuellaJ2kFileChannelDefinitionV0 channels[4];
  for (uint16_t c = 0; c < 4; ++c) {
    channels[c].channel = c;
    channels[c].kind =
        c == 3 ? EMUELLA_J2K_CHANNEL_KIND_OPACITY : EMUELLA_J2K_CHANNEL_KIND_COLOR;
    channels[c].association =
        c == 3 ? EMUELLA_J2K_CHANNEL_ASSOCIATION_IMAGE : (uint16_t)(3 - c);
  }
  file.channels = channels;
  file.channel_count = 4;
  file.has_capture_resolution = 1;
  file.capture.vertical_numerator = 4000;
  file.capture.vertical_denominator = 1;
  file.capture.horizontal_numerator = 2000;
  file.capture.horizontal_denominator = 1;
  file.has_display_resolution = 1;
  file.display.vertical_numerator = 50;
  file.display.vertical_denominator = 1;
  file.display.vertical_exponent = 2;
  file.display.horizontal_numerator = 1;
  file.display.horizontal_denominator = 2;
  file.display.horizontal_exponent = 4;
  EmuellaJ2kMj2TrackOptionsV0 place;
  ENCODE_INIT(place);
  memcpy(place.language, "mri", 3);
  video.track = &place;
  video.timescale = 24000;
  video.original_format = EMUELLA_J2K_MJ2_ORIGINAL_TOP_LATER;
  video.has_graphics_mode = 1;
  video.has_pixel_aspect_ratio = 1;
  video.horizontal_spacing = 8;
  video.vertical_spacing = 9;
  video.has_clean_aperture = 1;
  video.clean_aperture.width_numerator = 15;
  video.clean_aperture.width_denominator = 2;
  video.clean_aperture.height_numerator = 5;
  video.clean_aperture.height_denominator = 1;
  video.clean_aperture.horizontal_offset_numerator = -1;
  video.clean_aperture.horizontal_offset_denominator = 4;
  video.clean_aperture.vertical_offset_numerator = 1;
  video.clean_aperture.vertical_offset_denominator = 2;
  video.has_display_size = 1;
  video.display_width = 640 << 16;
  video.display_height = (360 << 16) | 0x8000;
  video.has_matrix = 1;
  video.matrix.b = 0x10000;
  video.matrix.c = -0x10000;
  video.matrix.tx = 0x240000;
  video.matrix.ty = -5;
  video.layer = -3;
  uint32_t track = 0;
  JPX_OK(emuella_j2k_mj2_writer_add_video_track(one.file, &video, &track, NULL));
  assert(track == 1);

  EmuellaJ2kMj2AudioOptionsV0 audio;
  ENCODE_INIT(audio);
  ENCODE_INIT(place);
  place.not_in_movie = 1;
  place.alternate_group = 4;
  memcpy(place.language, "eng", 3);
  audio.track = &place;
  audio.format = EMUELLA_J2K_MJ2_FORMAT_OFFSET_BINARY;
  audio.channels = 1;
  audio.bits_per_sample = 8;
  audio.sample_rate = 8000;
  JPX_OK(emuella_j2k_mj2_writer_add_audio_track(one.file, &audio, &track, NULL));
  assert(track == 2);
  mj2_write_again(&one, 0);
  mj2_sound(&one, 2, 11);
  ENCODE_INIT(place);
  place.disabled = 1;
  place.alternate_group = 4;
  audio.format = EMUELLA_J2K_MJ2_FORMAT_TWOS_COMPLEMENT;
  audio.channels = 2;
  audio.bits_per_sample = 16;
  audio.sample_rate = 44100;
  audio.balance = 0x30;
  audio.has_volume = 1;
  audio.volume = 0x60;
  JPX_OK(emuella_j2k_mj2_writer_add_audio_track(one.file, &audio, &track, NULL));
  assert(track == 3);
  mj2_sound(&one, 3, 12);
  JPX_OK(mj2_encode(&one, 9, 6, 4, 0, 2, 1001, NULL));
  mj2_sound(&one, 2, 6);
  mj2_sound(&one, 3, 24);
  mj2_write_again(&one, 2);

  EmuellaJ2kMj2EditV0 edits[3];
  memset(edits, 0, sizeof(edits));
  edits[0].duration = 20;
  edits[0].kind = EMUELLA_J2K_MJ2_EDIT_EMPTY;
  edits[1].duration = 70;
  edits[1].kind = EMUELLA_J2K_MJ2_EDIT_MEDIA;
  edits[1].media_time = 700;
  edits[2].duration = 45;
  edits[2].kind = EMUELLA_J2K_MJ2_EDIT_DWELL;
  edits[2].media_time = 2500;
  JPX_OK(emuella_j2k_mj2_writer_set_edits(one.file, 1, edits, 3, NULL));
  mj2_finish(&one);
}

static void test_mj2_write_fields(const char *directory) {
  EmuellaJ2kMj2WriteOptionsV0 options;
  ENCODE_INIT(options);
  options.timescale = 1000;
  struct Mj2Writing one = mj2_start(directory, "mj2-fields.mj2", &options);
  EmuellaJ2kFileOptionsV0 file;
  EmuellaJ2kMj2VideoOptionsV0 video;
  mj2_video(&video, &file, EMUELLA_J2K_FILE_COLOR_SYCC);
  video.fields = EMUELLA_J2K_MJ2_FIELDS_BOTTOM_FIRST;
  uint32_t track = 0;
  JPX_OK(emuella_j2k_mj2_writer_add_video_track(one.file, &video, &track, NULL));
  mj2_write_again(&one, 0);
  JPX_OK(mj2_encode(&one, 8, 8, 3, 1, 2, 1000, NULL));
  mj2_finish(&one);
}

static void test_mj2_write(const char *directory) {
  test_mj2_write_plain(directory);
  test_mj2_write_described(directory);
  test_mj2_write_fields(directory);
}
