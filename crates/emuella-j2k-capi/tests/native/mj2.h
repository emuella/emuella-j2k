/* Project-authored native journey over Motion JPEG 2000 files. mj2_fixtures.rs
 * makes the files, and mj2_answers.rs writes what the Rust facade says of each: a
 * line for each structure of this ABI, with its fields in order. What follows
 * writes the same lines from the ABI. */

ASSERT_LAYOUT(EmuellaJ2kMj2MatrixV0, 24, 4);
ASSERT_OFFSET(EmuellaJ2kMj2MatrixV0, a, 0);
ASSERT_OFFSET(EmuellaJ2kMj2MatrixV0, b, 4);
ASSERT_OFFSET(EmuellaJ2kMj2MatrixV0, c, 8);
ASSERT_OFFSET(EmuellaJ2kMj2MatrixV0, d, 12);
ASSERT_OFFSET(EmuellaJ2kMj2MatrixV0, tx, 16);
ASSERT_OFFSET(EmuellaJ2kMj2MatrixV0, ty, 20);
ASSERT_LAYOUT(EmuellaJ2kMj2MovieInfoV0, 96, 8);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, compatible_brand_count, 16);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, track_count, 24);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, duration, 32);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, creation_time, 40);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, modification_time, 48);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, timescale, 56);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, rate, 60);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, matrix, 64);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, volume, 88);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, has_duration, 90);
ASSERT_OFFSET(EmuellaJ2kMj2MovieInfoV0, reserved_bytes, 91);
ASSERT_LAYOUT(EmuellaJ2kMj2TrackV0, 152, 8);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, edit_count, 16);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, description_count, 24);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, creation_time, 32);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, modification_time, 40);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, duration, 48);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, media_duration, 56);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, sample_duration, 64);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, id, 72);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, timescale, 76);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, sample_count, 80);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, width, 84);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, height, 88);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, matrix, 92);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, layer, 116);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, alternate_group, 118);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, volume, 120);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, balance, 122);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, graphics_mode, 124);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, opcolor, 126);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, handler, 132);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, language, 136);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, media, 139);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, enabled, 140);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, in_movie, 141);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, in_preview, 142);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, size_is_aspect_ratio, 143);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, has_duration, 144);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, has_media_duration, 145);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, has_samples, 146);
ASSERT_OFFSET(EmuellaJ2kMj2TrackV0, reserved_bytes, 147);
ASSERT_LAYOUT(EmuellaJ2kMj2EditV0, 24, 8);
ASSERT_OFFSET(EmuellaJ2kMj2EditV0, duration, 0);
ASSERT_OFFSET(EmuellaJ2kMj2EditV0, media_time, 8);
ASSERT_OFFSET(EmuellaJ2kMj2EditV0, kind, 16);
ASSERT_OFFSET(EmuellaJ2kMj2EditV0, reserved_bytes, 17);
ASSERT_LAYOUT(EmuellaJ2kMj2CleanApertureV0, 32, 4);
ASSERT_OFFSET(EmuellaJ2kMj2CleanApertureV0, width_numerator, 0);
ASSERT_OFFSET(EmuellaJ2kMj2CleanApertureV0, width_denominator, 4);
ASSERT_OFFSET(EmuellaJ2kMj2CleanApertureV0, height_numerator, 8);
ASSERT_OFFSET(EmuellaJ2kMj2CleanApertureV0, height_denominator, 12);
ASSERT_OFFSET(EmuellaJ2kMj2CleanApertureV0, horizontal_offset_numerator, 16);
ASSERT_OFFSET(EmuellaJ2kMj2CleanApertureV0, horizontal_offset_denominator, 20);
ASSERT_OFFSET(EmuellaJ2kMj2CleanApertureV0, vertical_offset_numerator, 24);
ASSERT_OFFSET(EmuellaJ2kMj2CleanApertureV0, vertical_offset_denominator, 28);
ASSERT_LAYOUT(EmuellaJ2kMj2DescriptionV0, 128, 8);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, jp2_header_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, prefix_bytes, 24);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, profiles_bytes, 32);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, width, 40);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, height, 44);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, horizontal_resolution, 48);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, vertical_resolution, 52);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, horizontal_spacing, 56);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, vertical_spacing, 60);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, clean_aperture, 64);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, sample_rate, 96);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, sampling_rate, 100);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, components, 104);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, depth, 106);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, channels, 108);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, bits_per_sample, 110);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, other_format, 112);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, format, 116);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, fields, 117);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, original_format, 118);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, horizontal_subsampling, 119);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, vertical_subsampling, 120);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, horizontal_subsampling_offset, 121);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, vertical_subsampling_offset, 122);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, has_profiles, 123);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, has_subsampling, 124);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, has_pixel_aspect_ratio, 125);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, has_clean_aperture, 126);
ASSERT_OFFSET(EmuellaJ2kMj2DescriptionV0, has_sampling_rate, 127);
ASSERT_LAYOUT(EmuellaJ2kMj2SampleV0, 48, 8);
ASSERT_OFFSET(EmuellaJ2kMj2SampleV0, offset, 0);
ASSERT_OFFSET(EmuellaJ2kMj2SampleV0, decode_time, 8);
ASSERT_OFFSET(EmuellaJ2kMj2SampleV0, composition_time, 16);
ASSERT_OFFSET(EmuellaJ2kMj2SampleV0, description, 24);
ASSERT_OFFSET(EmuellaJ2kMj2SampleV0, index, 32);
ASSERT_OFFSET(EmuellaJ2kMj2SampleV0, duration, 36);
ASSERT_OFFSET(EmuellaJ2kMj2SampleV0, data_bytes, 40);
ASSERT_LAYOUT(EmuellaJ2kMj2PresentedV0, 88, 8);
ASSERT_OFFSET(EmuellaJ2kMj2PresentedV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kMj2PresentedV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kMj2PresentedV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kMj2PresentedV0, media_time, 16);
ASSERT_OFFSET(EmuellaJ2kMj2PresentedV0, edit, 24);
ASSERT_OFFSET(EmuellaJ2kMj2PresentedV0, sample, 32);
ASSERT_OFFSET(EmuellaJ2kMj2PresentedV0, is_shown, 80);
ASSERT_OFFSET(EmuellaJ2kMj2PresentedV0, has_edit, 81);
ASSERT_OFFSET(EmuellaJ2kMj2PresentedV0, reserved_bytes, 82);

static void mj2_matrix(FILE *text, const EmuellaJ2kMj2MatrixV0 *one) {
  fprintf(text, " %" PRId32 " %" PRId32 " %" PRId32 " %" PRId32 " %" PRId32 " %" PRId32, one->a,
          one->b, one->c, one->d, one->tx, one->ty);
}

static void mj2_track(FILE *text, const EmuellaJ2kMj2TrackV0 *one) {
  JPX_PREFIX(*one);
  fprintf(text, "track %zu %zu %" PRIu64 " %" PRIu64 " %" PRIu64 " %" PRIu64 " %" PRIu64,
          one->edit_count, one->description_count, one->creation_time, one->modification_time,
          one->duration, one->media_duration, one->sample_duration);
  fprintf(text, " %" PRIu32 " %" PRIu32 " %" PRIu32 " %" PRIu32 " %" PRIu32, one->id,
          one->timescale, one->sample_count, one->width, one->height);
  mj2_matrix(text, &one->matrix);
  fprintf(text, " %d %d %d %d %u %u %u %u ", one->layer, one->alternate_group, one->volume,
          one->balance, one->graphics_mode, one->opcolor[0], one->opcolor[1], one->opcolor[2]);
  jpx_hex(text, one->handler, 4);
  fputc(' ', text);
  jpx_hex(text, one->language, 3);
  fprintf(text, " %u %u %u %u %u %u %u %u\n", one->media, one->enabled, one->in_movie,
          one->in_preview, one->size_is_aspect_ratio, one->has_duration, one->has_media_duration,
          one->has_samples);
}

static void mj2_description(FILE *text, const EmuellaJ2kMj2Movie *movie, uint32_t track,
                            size_t index) {
  EmuellaJ2kMj2DescriptionV0 one;
  JPX_OK(emuella_j2k_mj2_movie_description(movie, track, index, 1, &one, NULL));
  JPX_PREFIX(one);
  const EmuellaJ2kMj2CleanApertureV0 *shown = &one.clean_aperture;
  fprintf(text, "description %zu %zu %zu %" PRIu32 " %" PRIu32 " %" PRIu32 " %" PRIu32,
          one.jp2_header_bytes, one.prefix_bytes, one.profiles_bytes, one.width, one.height,
          one.horizontal_resolution, one.vertical_resolution);
  fprintf(text, " %" PRIu32 " %" PRIu32 " %" PRIu32 " %" PRIu32 " %" PRIu32 " %" PRIu32,
          one.horizontal_spacing, one.vertical_spacing, shown->width_numerator,
          shown->width_denominator, shown->height_numerator, shown->height_denominator);
  fprintf(text, " %" PRId32 " %" PRIu32 " %" PRId32 " %" PRIu32 " %" PRIu32 " %" PRIu32,
          shown->horizontal_offset_numerator, shown->horizontal_offset_denominator,
          shown->vertical_offset_numerator, shown->vertical_offset_denominator, one.sample_rate,
          one.sampling_rate);
  fprintf(text, " %u %u %u %u ", one.components, one.depth, one.channels, one.bits_per_sample);
  jpx_hex(text, one.other_format, 4);
  fprintf(text, " %u %u %u %u %u %u %u", one.format, one.fields, one.original_format,
          one.horizontal_subsampling, one.vertical_subsampling, one.horizontal_subsampling_offset,
          one.vertical_subsampling_offset);
  fprintf(text, " %u %u %u %u %u\n", one.has_profiles, one.has_subsampling,
          one.has_pixel_aspect_ratio, one.has_clean_aperture, one.has_sampling_rate);
  if (one.format != EMUELLA_J2K_MJ2_FORMAT_MOTION_JPEG_2000)
    return;
  const size_t sizes[3] = {one.jp2_header_bytes, one.prefix_bytes, one.profiles_bytes};
  fputs("data", text);
  for (uint8_t data = 0; data < 3; ++data) {
    JPX_BYTES(bytes, sizes[data],
              emuella_j2k_mj2_movie_copy_description_data(movie, track, index, data, bytes,
                                                          sizes[data], NULL));
    fputc(' ', text);
    jpx_hex(text, bytes, sizes[data]);
    free(bytes);
  }
  fputc('\n', text);
}

static void mj2_sample(FILE *text, const EmuellaJ2kMj2SampleV0 *one) {
  fprintf(text, " %" PRIu64 " %" PRIu64 " %" PRIu64 " %zu %" PRIu32 " %" PRIu32 " %zu",
          one->offset, one->decode_time, one->composition_time, one->description, one->index,
          one->duration, one->data_bytes);
}

static void mj2_samples(FILE *text, const EmuellaJ2kMj2Movie *movie, uint32_t track,
                        size_t count) {
  EmuellaJ2kMj2SampleV0 *samples = (EmuellaJ2kMj2SampleV0 *)calloc(count + 1, sizeof(*samples));
  EmuellaJ2kError *error = NULL;
  assert(samples != NULL);
  /* One more than none says why a track without samples has none. */
  EmuellaJ2kStatus status =
      emuella_j2k_mj2_movie_sample(movie, track, 0, count == 0 ? 1 : count, samples, &error);
  if (status != EMUELLA_J2K_STATUS_OK) {
    jpx_refused(text, status, error);
    free(samples);
    return;
  }
  size_t length = 0;
  for (size_t index = 0; index < count; ++index) {
    fputs("sample", text);
    mj2_sample(text, &samples[index]);
    fputc('\n', text);
    length += samples[index].data_bytes;
  }
  free(samples);
  JPX_BYTES(bytes, length,
            emuella_j2k_mj2_movie_copy_samples(movie, track, 0, count, bytes, length, NULL));
  fputs("bytes ", text);
  jpx_hex(text, bytes, length);
  fputc('\n', text);
  free(bytes);
  /* The times of MJ2_ANSWER_TIMES. */
  for (uint64_t time = 0; time < 150; time += 10) {
    EmuellaJ2kMj2PresentedV0 one;
    status = emuella_j2k_mj2_movie_sample_at(movie, track, time, 600, &one, &error);
    if (status != EMUELLA_J2K_STATUS_OK) {
      jpx_refused(text, status, error);
      error = NULL;
      continue;
    }
    JPX_PREFIX(one);
    fprintf(text, "shown %" PRIu64 " %zu", one.media_time, one.edit);
    mj2_sample(text, &one.sample);
    fprintf(text, " %u %u\n", one.is_shown, one.has_edit);
  }
}

/* The requests of MJ2_ANSWER_CASES. */
static const struct ContainerCase MJ2_CASES[4] = {
    {EMUELLA_J2K_DECODE_MODE_COMPONENTS, EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 0, 0,
     EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_DECODE_MODE_COMPONENTS, EMUELLA_J2K_WINDOW_REGION, 1, 0, 3, 2, 1, 0, 0,
     EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_DECODE_MODE_RENDERED, EMUELLA_J2K_WINDOW_IMAGE, 0, 0, 0, 0, 0, 0, 0,
     EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
    {EMUELLA_J2K_DECODE_MODE_RENDERED, EMUELLA_J2K_WINDOW_REGION, 1, 0, 3, 2, 0, 0, 0,
     EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE, 0},
};

static void mj2_pictures(FILE *text, const EmuellaJ2kMj2Movie *movie, uint32_t track,
                         uint32_t index) {
  for (uint8_t picture = 0; picture < 5; ++picture) {
    for (size_t at = 0; at < 4; ++at) {
      const EmuellaJ2kContainerDecodeRequestV0 request = container_request(&MJ2_CASES[at]);
      EmuellaJ2kImage *image = NULL;
      EmuellaJ2kError *error = NULL;
      EmuellaJ2kStatus status = emuella_j2k_mj2_movie_decode(movie, track, index, picture,
                                                             &request, NULL, &image, &error);
      if (status == EMUELLA_J2K_STATUS_OK) {
        jpx_image(text, image);
      } else {
        assert(image == NULL);
        jpx_refused(text, status, error);
      }
    }
  }
}

static EmuellaJ2kStatus mj2_open(const uint8_t *bytes, size_t length, EmuellaJ2kMj2Movie **movie,
                                 EmuellaJ2kError **error) {
  struct FileSource context = {{bytes, length}, 0, NULL};
  EmuellaJ2kSourceV0 source = file_source(&context);
  EmuellaJ2kStatus status = emuella_j2k_mj2_movie_create_positioned(&source, NULL, movie, error);
  assert(context.read == length);
  return status;
}

static void mj2_movie(FILE *text, const EmuellaJ2kMj2Movie *movie) {
  EmuellaJ2kMj2MovieInfoV0 info;
  JPX_OK(emuella_j2k_mj2_movie_info(movie, &info, NULL));
  JPX_PREFIX(info);
  fprintf(text, "movie %zu %zu %" PRIu64 " %" PRIu64 " %" PRIu64 " %" PRIu32 " %" PRId32,
          info.compatible_brand_count, info.track_count, info.duration, info.creation_time,
          info.modification_time, info.timescale, info.rate);
  mj2_matrix(text, &info.matrix);
  fprintf(text, " %d %u ", info.volume, info.has_duration);
  size_t length = 4 * info.compatible_brand_count;
  JPX_BYTES(brands, length,
            emuella_j2k_mj2_movie_copy_compatible_brands(movie, brands, length, NULL));
  jpx_hex(text, brands, length);
  fputc('\n', text);
  free(brands);

  JPX_LIST(EmuellaJ2kMj2TrackV0, tracks, info.track_count,
           emuella_j2k_mj2_movie_track(movie, 0, info.track_count, tracks, NULL));
  for (size_t at = 0; at < info.track_count; ++at) {
    const EmuellaJ2kMj2TrackV0 *track = &tracks[at];
    mj2_track(text, track);
    JPX_LIST(EmuellaJ2kMj2EditV0, edits, track->edit_count,
             emuella_j2k_mj2_movie_edit(movie, track->id, 0, track->edit_count, edits, NULL));
    for (size_t index = 0; index < track->edit_count; ++index)
      fprintf(text, "edit %" PRIu64 " %" PRIu64 " %u\n", edits[index].duration,
              edits[index].media_time, edits[index].kind);
    free(edits);
    for (size_t index = 0; index < track->description_count; ++index)
      mj2_description(text, movie, track->id, index);
    mj2_samples(text, movie, track->id, track->sample_count);
    if (track->media != EMUELLA_J2K_MJ2_MEDIA_VIDEO)
      continue;
    for (uint32_t index = 0; index < track->sample_count; ++index)
      mj2_pictures(text, movie, track->id, index);
  }
  free(tracks);
}

/* Every description, sample and picture of a file, or its refusal, is what the
 * facade says. */
static void test_mj2_answers(const char *directory, const char *name) {
  char path[64];
  size_t length = 0, expected_length = 0, actual_length = 0;
  assert(snprintf(path, sizeof(path), "mj2-%s.mj2", name) > 0);
  uint8_t *bytes = general_read_file(directory, path, &length);
  assert(snprintf(path, sizeof(path), "mj2-%s.answers", name) > 0);
  uint8_t *expected = general_read_file(directory, path, &expected_length);
  EmuellaJ2kMj2Movie *movie = NULL;
  EmuellaJ2kError *error = NULL;
  EmuellaJ2kStatus status = mj2_open(bytes, length, &movie, &error);
  /* The handle owns what it read. */
  free(bytes);

  FILE *text = tmpfile();
  assert(text != NULL);
  if (status == EMUELLA_J2K_STATUS_OK) {
    assert(movie != NULL && error == NULL);
    mj2_movie(text, movie);
  } else {
    assert(movie == NULL);
    jpx_refused(text, status, error);
  }
  char *actual = jpx_text(text, &actual_length);
  jpx_same_text(name, actual, actual_length, expected, expected_length);
  free(actual);
  free(expected);
  emuella_j2k_mj2_movie_destroy(movie);
}

/* Null, a limit, numbers that the file does not have, and a picture that
 * outlives the file. */
static void test_mj2_refusals(const char *directory) {
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "mj2-plain.mj2", &length);
  struct FileSource context = {{bytes, length}, 0, NULL};
  EmuellaJ2kSourceV0 source = file_source(&context);
  EmuellaJ2kContainerOptionsV0 options;
  ENCODE_INIT(options);
  options.max_file_bytes = length - 1;
  EmuellaJ2kMj2Movie *movie = NULL;
  assert(emuella_j2k_mj2_movie_create_positioned(&source, &options, &movie, NULL) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(movie == NULL && context.read == 0);
  assert(emuella_j2k_mj2_movie_create_positioned(NULL, NULL, &movie, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  JPX_OK(mj2_open(bytes, length, &movie, NULL));
  free(bytes);

  EmuellaJ2kMj2SampleV0 samples[4];
  memset(samples, 0, sizeof(samples));
  assert(emuella_j2k_mj2_movie_sample(movie, 1, 0, 4, samples, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(emuella_j2k_mj2_movie_sample(movie, 2, 0, 1, samples, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(samples[0].offset == 0);
  JPX_OK(emuella_j2k_mj2_movie_sample(movie, 1, 0, 3, samples, NULL));
  uint8_t byte = 0;
  assert(emuella_j2k_mj2_movie_copy_samples(movie, 1, 0, 1, &byte, 1, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(byte == 0);

  EmuellaJ2kContainerDecodeRequestV0 request = container_request(&MJ2_CASES[2]);
  EmuellaJ2kImage *image = NULL;
  assert(emuella_j2k_mj2_movie_decode(movie, 1, 3, 0, &request, NULL, &image, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(image == NULL);
  const EmuellaJ2kIccOptionsV0 icc = jpx_icc();
  JPX_OK(emuella_j2k_mj2_movie_decode(movie, 1, 2, 0, &request, &icc, &image, NULL));
  emuella_j2k_mj2_movie_destroy(movie);
  EmuellaJ2kImageInfoV0 info;
  JPX_OK(emuella_j2k_image_info(image, &info, NULL));
  assert(info.width == 7 && info.height == 5);
  emuella_j2k_image_destroy(image);
  emuella_j2k_mj2_movie_destroy(NULL);
}

static void test_mj2_final_instant(const char *directory) {
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "mj2-no_end.mj2", &length);
  EmuellaJ2kMj2Movie *movie = NULL;
  JPX_OK(mj2_open(bytes, length, &movie, NULL));
  free(bytes);
  EmuellaJ2kMj2PresentedV0 shown;
  JPX_OK(emuella_j2k_mj2_movie_sample_at(movie, 1, 4004, 60000, &shown, NULL));
  assert(shown.is_shown && shown.sample.index == 2 && shown.media_time == 2002);
  for (uint64_t time = 4005; time <= 4006; ++time) {
    memset(&shown, 0, sizeof(shown));
    assert(emuella_j2k_mj2_movie_sample_at(movie, 1, time, 60000, &shown, NULL) ==
           EMUELLA_J2K_STATUS_UNSUPPORTED);
    assert(shown.struct_size == 0);
  }
  emuella_j2k_mj2_movie_destroy(movie);
}

static void test_mj2(const char *directory) {
  static const char *const names[] = {
      "cut",          "described", "empty",    "encrypted", "fields",    "fragments",
      "many_samples", "no_end",    "no_movie", "other",     "palette",   "plain",
      "prefixed",     "profile",   "reordered", "still_image",
  };
  for (size_t index = 0; index < sizeof(names) / sizeof(names[0]); ++index)
    test_mj2_answers(directory, names[index]);
  test_mj2_final_instant(directory);
  test_mj2_refusals(directory);
}
