/* Project-authored native journey over the extensions of Part 2. It describes the
 * case "together-staged" of part2_fixtures.rs, and the bytes must be those that
 * the Rust facade gave the fixture generator for the same description. */

ASSERT_LAYOUT(EmuellaJ2kEncodeNumbersV0, 16, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeNumbersV0, values, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeNumbersV0, count, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeNumbersV0, kind, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeNumbersV0, reserved_bytes, 13);
ASSERT_LAYOUT(EmuellaJ2kEncodeGammaV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, exponent, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, toe_slope, 20);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, threshold, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, continuity_a, 28);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, continuity_b, 32);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, coded_bits, 36);
ASSERT_OFFSET(EmuellaJ2kEncodeGammaV0, reserved_bytes, 37);
ASSERT_LAYOUT(EmuellaJ2kEncodePointTableV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, values, 16);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, value_count, 24);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, minimum, 28);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, maximum, 32);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, precision, 36);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, coded_bits, 37);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, coded_signed, 38);
ASSERT_OFFSET(EmuellaJ2kEncodePointTableV0, reserved_byte, 39);
ASSERT_LAYOUT(EmuellaJ2kEncodeDecompositionV0, 56, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, splits, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, depths, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, structure, 32);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, split_count, 40);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, depth_count, 44);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, structure_count, 48);
ASSERT_OFFSET(EmuellaJ2kEncodeDecompositionV0, reserved_word, 52);
ASSERT_LAYOUT(EmuellaJ2kEncodeKernelStepV0, 24, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelStepV0, integers, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelStepV0, reals, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelStepV0, coefficient_count, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelStepV0, residue, 20);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelStepV0, exponent, 22);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelStepV0, reserved_byte, 23);
ASSERT_LAYOUT(EmuellaJ2kEncodeKernelV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelV0, scale, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelV0, steps, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelV0, step_count, 32);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelV0, kind, 36);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelV0, starts_odd, 37);
ASSERT_OFFSET(EmuellaJ2kEncodeKernelV0, reserved_bytes, 38);
ASSERT_LAYOUT(EmuellaJ2kEncodePart2ComponentV0, 64, 8);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, gamma, 16);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, table, 24);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, deadzone_adjustments, 32);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, decomposition, 40);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, kernel, 48);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, deadzone_count, 56);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, point_transform, 60);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, deadzone, 61);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, trellis, 62);
ASSERT_OFFSET(EmuellaJ2kEncodePart2ComponentV0, reserved_byte, 63);
ASSERT_LAYOUT(EmuellaJ2kEncodeComponentCollectionV0, 56, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentCollectionV0, inputs, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentCollectionV0, outputs, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentCollectionV0, input_count, 16);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentCollectionV0, output_count, 20);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentCollectionV0, array, 24);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentCollectionV0, offsets, 40);
ASSERT_LAYOUT(EmuellaJ2kEncodeComponentStageV0, 16, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentStageV0, collections, 0);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentStageV0, collection_count, 8);
ASSERT_OFFSET(EmuellaJ2kEncodeComponentStageV0, reserved_word, 12);
ASSERT_LAYOUT(EmuellaJ2kEncodePart2V0, 64, 8);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, components, 16);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, component_stages, 24);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, dc_offsets, 32);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, component_count, 48);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, component_stage_count, 52);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, bypass_start, 56);
ASSERT_OFFSET(EmuellaJ2kEncodePart2V0, reserved_bytes, 57);

enum { PART2_WIDTH = 31, PART2_HEIGHT = 26, PART2_BANDS = 10 };

static uint8_t part2_sample(uint32_t c, uint32_t x, uint32_t y, int is_signed) {
  uint32_t value = (x * (5 + c) + y * 3 + (x * y + c * 7) % 11) / 2 % 256;
  return (uint8_t)(is_signed ? value - 128 : value);
}

static void test_encode_part2(const char *directory) {
  static uint8_t samples[3][PART2_HEIGHT * PART2_WIDTH];
  EmuellaJ2kEncodeComponentV0 components[3];
  EmuellaJ2kEncodeStepV0 fine[PART2_BANDS], derived;
  memset(fine, 0, sizeof(fine));
  memset(&derived, 0, sizeof(derived));
  for (uint32_t band = 0; band < PART2_BANDS; ++band) {
    fine[band].exponent = (uint8_t)(13 + band % 2);
    fine[band].mantissa = 300;
  }
  derived.exponent = 12;
  derived.mantissa = 5;
  for (uint32_t c = 0; c < 3; ++c) {
    for (uint32_t y = 0; y < PART2_HEIGHT; ++y)
      for (uint32_t x = 0; x < PART2_WIDTH; ++x)
        samples[c][y * PART2_WIDTH + x] = part2_sample(c, x, y, c == 2);
    ENCODE_INIT(components[c]);
    components[c].samples = samples[c];
    components[c].sample_bytes = sizeof(samples[c]);
    components[c].stride_bytes = PART2_WIDTH;
    components[c].bits_per_sample = 8;
    components[c].is_signed = c == 2;
    components[c].quantization = c == 2 ? EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED
                                        : EMUELLA_J2K_QUANTIZATION_SCALAR_EXPOUNDED;
    components[c].steps = c == 2 ? &derived : fine;
    components[c].step_count = c == 2 ? 1 : PART2_BANDS;
  }
  EmuellaJ2kEncodeImageV0 image;
  ENCODE_INIT(image);
  image.width = PART2_WIDTH;
  image.height = PART2_HEIGHT;
  image.components = components;
  image.component_count = 3;
  EmuellaJ2kEncodeCodingV0 coding;
  ENCODE_INIT(coding);
  coding.decomposition_levels = 2;
  coding.code_block_width_exponent = 6;
  coding.code_block_height_exponent = 6;
  coding.code_block_style = EMUELLA_J2K_CODE_BLOCK_BYPASS;
  EmuellaJ2kEncodeOptionsV0 options;
  ENCODE_INIT(options);
  options.coding = &coding;

  /* How each component is split, and how many steps and deadzones that asks for. */
  static const uint8_t splits[] = {EMUELLA_J2K_SPLIT_HORIZONTAL, EMUELLA_J2K_SPLIT_BOTH};
  static const uint8_t depths[] = {2};
  static const uint8_t structure[] = {EMUELLA_J2K_SPLIT_VERTICAL, EMUELLA_J2K_SPLIT_NONE,
                                      EMUELLA_J2K_SPLIT_BOTH, EMUELLA_J2K_SPLIT_VERTICAL};
  EmuellaJ2kEncodeDecompositionV0 decomposition;
  ENCODE_INIT(decomposition);
  decomposition.splits = splits;
  decomposition.split_count = ENCODE_COUNT(splits);
  decomposition.depths = depths;
  decomposition.depth_count = ENCODE_COUNT(depths);
  decomposition.structure = structure;
  decomposition.structure_count = ENCODE_COUNT(structure);
  EmuellaJ2kError *error = NULL;
  size_t count = 0;
  assert(emuella_j2k_encode_sub_band_gains(&decomposition, NULL, 0, &count, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL && count == PART2_BANDS);

  static const double predict[] = {-0.625}, update[] = {0.375};
  EmuellaJ2kEncodeKernelStepV0 steps[2];
  memset(steps, 0, sizeof(steps));
  steps[0].reals = predict;
  steps[1].reals = update;
  steps[0].coefficient_count = steps[1].coefficient_count = 1;
  EmuellaJ2kEncodeKernelV0 kernel;
  ENCODE_INIT(kernel);
  kernel.kind = EMUELLA_J2K_KERNEL_IRREVERSIBLE;
  /* What the steps give the low-pass band. */
  kernel.scale = 1 + 2 * update[0] * (1 + 2 * predict[0]);
  kernel.steps = steps;
  kernel.step_count = ENCODE_COUNT(steps);

  static const uint32_t values[] = {0, 255};
  EmuellaJ2kEncodePointTableV0 table;
  ENCODE_INIT(table);
  table.values = values;
  table.value_count = ENCODE_COUNT(values);
  table.maximum = UINT32_MAX;
  table.precision = 8;
  table.coded_bits = 10;
  int16_t adjustments[PART2_BANDS];
  for (uint32_t band = 0; band < PART2_BANDS; ++band) adjustments[band] = 4000;
  static const int16_t one = -1234;
  EmuellaJ2kEncodePart2ComponentV0 own[3];
  for (uint32_t c = 0; c < 3; ++c) ENCODE_INIT(own[c]);
  own[0].point_transform = EMUELLA_J2K_POINT_TRANSFORM_TABLE;
  own[0].table = &table;
  own[0].deadzone = EMUELLA_J2K_DEADZONE_EXPOUNDED;
  own[0].deadzone_adjustments = adjustments;
  own[0].deadzone_count = PART2_BANDS;
  own[0].decomposition = &decomposition;
  own[0].kernel = &kernel;
  own[1].trellis = 1;
  own[1].decomposition = &decomposition;
  own[2].point_transform = EMUELLA_J2K_POINT_TRANSFORM_SIGN_MAGNITUDE;
  own[2].deadzone = EMUELLA_J2K_DEADZONE_DERIVED;
  own[2].deadzone_adjustments = &one;
  own[2].deadzone_count = 1;
  own[2].kernel = &kernel;

  /* The first two components of the codestream make those of the image. */
  static const uint16_t pair[] = {0, 1}, alone[] = {2};
  static const double array[] = {1, 0.5, 0.5, -1};
  static const float offsets[] = {512, 128};
  EmuellaJ2kEncodeComponentCollectionV0 collections[2];
  memset(collections, 0, sizeof(collections));
  collections[0].inputs = collections[0].outputs = pair;
  collections[0].input_count = collections[0].output_count = 2;
  collections[0].array.kind = EMUELLA_J2K_NUMBERS_FLOAT_64;
  collections[0].array.values = array;
  collections[0].array.count = ENCODE_COUNT(array);
  collections[0].offsets.kind = EMUELLA_J2K_NUMBERS_FLOAT_32;
  collections[0].offsets.values = offsets;
  collections[0].offsets.count = ENCODE_COUNT(offsets);
  collections[1].inputs = collections[1].outputs = alone;
  collections[1].input_count = collections[1].output_count = 1;
  EmuellaJ2kEncodeComponentStageV0 stage;
  memset(&stage, 0, sizeof(stage));
  stage.collections = collections;
  stage.collection_count = ENCODE_COUNT(collections);
  EmuellaJ2kEncodePart2V0 part2;
  ENCODE_INIT(part2);
  part2.components = own;
  part2.component_count = 3;
  part2.component_stages = &stage;
  part2.component_stage_count = 1;
  part2.bypass_start = EMUELLA_J2K_BYPASS_START_SECOND_BIT_PLANE;

  uint8_t coded[3] = {0, 0, 0};
  assert(emuella_j2k_encode_component_depths(&image, &part2, coded, 2, &count, &error) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(error != NULL && count == 3 && coded[0] == 0);
  emuella_j2k_error_destroy(error);
  assert(emuella_j2k_encode_component_depths(&image, &part2, coded, 3, &count, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL && count == 3 && coded[0] > 0 && coded[2] == 8);

  EmuellaJ2kEncodeMarkersV0 markers;
  ENCODE_INIT(markers);
  markers.part2 = &part2;
  EmuellaJ2kEncoded *encoded = NULL;
  assert(emuella_j2k_encode(&image, &options, &markers, NULL, NULL, &encoded, &error) ==
         EMUELLA_J2K_STATUS_OK);
  assert(error == NULL);
  encode_compare(encoded, directory, "encode-part2.bin");

  /* A caller of the first version, whose structure ends before the extensions,
   * has none of them. */
  EmuellaJ2kEncodeMarkersV0 first = markers;
  first.struct_size = offsetof(EmuellaJ2kEncodeMarkersV0, part2);
  first.part2 = (const EmuellaJ2kEncodePart2V0 *)&stage;
  derived.exponent = 14;
  for (uint32_t c = 0; c < 2; ++c) {
    components[c].quantization = EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED;
    components[c].steps = &derived;
    components[c].step_count = 1;
  }
  size_t sizes[2];
  for (uint32_t version = 0; version < 2; ++version) {
    assert(emuella_j2k_encode(&image, &options, version ? NULL : &first, NULL, NULL, &encoded,
                              &error) == EMUELLA_J2K_STATUS_OK);
    assert(error == NULL);
    assert(emuella_j2k_encoded_size(encoded, &sizes[version], &error) == EMUELLA_J2K_STATUS_OK);
    emuella_j2k_encoded_destroy(encoded);
  }
  assert(sizes[0] == sizes[1]);

  /* Arrays of the image's own, for which the codestream has fewer components. */
  static const uint16_t all[] = {0, 1, 2};
  float found[6], means[3];
  double variances[3];
  assert(emuella_j2k_encode_decorrelation(&image, NULL, all, 3, 2, NULL, NULL, found, 6, means,
                                          variances, &error) == EMUELLA_J2K_STATUS_OK);
  assert(error == NULL && variances[0] >= variances[1] && variances[1] >= variances[2]);
}
