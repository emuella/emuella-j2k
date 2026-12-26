/* Project-authored native journey over JPX files. jpx_fixtures.rs makes the
 * files, and jpx_answers.rs writes what the Rust facade says of each: a line for
 * each structure of this ABI, with its fields in order. What follows writes the
 * same lines from the ABI. */

#include <inttypes.h>

ASSERT_LAYOUT(EmuellaJ2kJpxCodestreamV0, 80, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, offset, 16);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, length, 24);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, fragment_count, 32);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, palette_bytes, 40);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, component_mapping_count, 48);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, width, 56);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, height, 60);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, component_count, 64);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, palette_entry_count, 66);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, palette_column_count, 68);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, kind, 70);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, has_image_header, 71);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, sample_format, 72);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, compression_type, 74);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, unknown_color_space, 75);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, intellectual_property, 76);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, has_palette, 77);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, has_component_mapping, 78);
ASSERT_OFFSET(EmuellaJ2kJpxCodestreamV0, reserved_byte, 79);
ASSERT_LAYOUT(EmuellaJ2kJpxColorV0, 56, 8);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, data_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, vendor_id, 24);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, space, 40);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, primaries, 44);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, transfer, 46);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, matrix, 48);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, method, 50);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, precedence, 51);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, approximation, 52);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, full_range, 53);
ASSERT_OFFSET(EmuellaJ2kJpxColorV0, reserved_bytes, 54);
ASSERT_LAYOUT(EmuellaJ2kJpxFileOptionsV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFileOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxFileOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFileOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxFileOptionsV0, max_file_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kJpxFileOptionsV0, max_bytes, 24);
ASSERT_OFFSET(EmuellaJ2kJpxFileOptionsV0, max_boxes, 32);
ASSERT_OFFSET(EmuellaJ2kJpxFileOptionsV0, reserved_word, 36);
ASSERT_LAYOUT(EmuellaJ2kJpxFileInfoV0, 160, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, fully_understand, 16);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, display, 24);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, departure_count, 32);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, compatible_brand_count, 40);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, requirement_count, 48);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, codestream_count, 56);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, top_level_codestream_count, 64);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, layer_count, 72);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, base_layer_count, 80);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, presentation_thread_count, 88);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, extension_count, 96);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, instruction_set_count, 104);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, composition_instruction_set_count, 112);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, data_reference_count, 120);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, metadata_count, 128);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, minor_version, 136);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, composition_width, 140);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, composition_height, 144);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, brand, 148);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, has_composition, 152);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, composition_repeats, 153);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, composition_repeats_forever, 154);
ASSERT_OFFSET(EmuellaJ2kJpxFileInfoV0, reserved_bytes, 155);
ASSERT_LAYOUT(EmuellaJ2kJpxDataReferenceV0, 24, 8);
ASSERT_OFFSET(EmuellaJ2kJpxDataReferenceV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxDataReferenceV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxDataReferenceV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxDataReferenceV0, data_bytes, 16);
ASSERT_LAYOUT(EmuellaJ2kJpxDecodeOptionsV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kJpxDecodeOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxDecodeOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxDecodeOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxDecodeOptionsV0, max_output_samples, 16);
ASSERT_OFFSET(EmuellaJ2kJpxDecodeOptionsV0, max_threads, 24);
ASSERT_OFFSET(EmuellaJ2kJpxDecodeOptionsV0, reserved_word, 28);
ASSERT_LAYOUT(EmuellaJ2kJpxDepartureV0, 48, 8);
ASSERT_OFFSET(EmuellaJ2kJpxDepartureV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxDepartureV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxDepartureV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxDepartureV0, message_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kJpxDepartureV0, offset, 24);
ASSERT_OFFSET(EmuellaJ2kJpxDepartureV0, doubt, 32);
ASSERT_OFFSET(EmuellaJ2kJpxDepartureV0, rule, 40);
ASSERT_OFFSET(EmuellaJ2kJpxDepartureV0, has_doubt, 41);
ASSERT_OFFSET(EmuellaJ2kJpxDepartureV0, reserved_bytes, 42);
ASSERT_LAYOUT(EmuellaJ2kJpxEntityV0, 8, 4);
ASSERT_OFFSET(EmuellaJ2kJpxEntityV0, number, 0);
ASSERT_OFFSET(EmuellaJ2kJpxEntityV0, kind, 4);
ASSERT_OFFSET(EmuellaJ2kJpxEntityV0, reserved_bytes, 5);
ASSERT_LAYOUT(EmuellaJ2kJpxExtensionV0, 80, 8);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, first_codestream, 16);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, first_layer, 24);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, codestream_header_count, 32);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, layer_header_count, 40);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, group_count, 48);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, thread_count, 56);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, repetitions, 64);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, frames, 68);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, start, 72);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, has_frames, 76);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, has_start, 77);
ASSERT_OFFSET(EmuellaJ2kJpxExtensionV0, reserved_bytes, 78);
ASSERT_LAYOUT(EmuellaJ2kJpxFragmentV0, 16, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFragmentV0, offset, 0);
ASSERT_OFFSET(EmuellaJ2kJpxFragmentV0, length, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFragmentV0, data_reference, 12);
ASSERT_OFFSET(EmuellaJ2kJpxFragmentV0, reserved_half, 14);
ASSERT_LAYOUT(EmuellaJ2kJpxGroupV0, 48, 8);
ASSERT_OFFSET(EmuellaJ2kJpxGroupV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxGroupV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxGroupV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxGroupV0, first_layer_header, 16);
ASSERT_OFFSET(EmuellaJ2kJpxGroupV0, layer_header_count, 24);
ASSERT_OFFSET(EmuellaJ2kJpxGroupV0, first_instruction_set, 32);
ASSERT_OFFSET(EmuellaJ2kJpxGroupV0, instruction_set_count, 40);
ASSERT_LAYOUT(EmuellaJ2kJpxInstructionV0, 64, 8);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, x, 16);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, y, 20);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, width, 24);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, height, 28);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, crop_x, 32);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, crop_y, 36);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, crop_width, 40);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, crop_height, 44);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, life, 48);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, next_use, 52);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, has_size, 56);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, has_crop, 57);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, persists, 58);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, waits, 59);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, quarter_turns, 60);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, flipped, 61);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, is_reserved, 62);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionV0, reserved_byte, 63);
ASSERT_LAYOUT(EmuellaJ2kJpxInstructionSetV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetV0, instruction_count, 16);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetV0, reserved_message_bytes, 24);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetV0, tick, 32);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetV0, repeats, 36);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetV0, repeats_forever, 38);
ASSERT_OFFSET(EmuellaJ2kJpxInstructionSetV0, reserved_byte, 39);
ASSERT_LAYOUT(EmuellaJ2kJpxLayerV0, 112, 8);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, codestream_count, 16);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, color_count, 24);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, channel_definition_count, 32);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, registration_count, 40);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, pixel_format_count, 48);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, chroma_key_bytes, 56);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, capture_resolution, 64);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, default_display_resolution, 80);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, grid_x, 96);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, grid_y, 98);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, opacity, 100);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, chroma_key_channels, 101);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, has_channel_definitions, 102);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, has_registration, 103);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, has_pixel_formats, 104);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, has_capture_resolution, 105);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, has_default_display_resolution, 106);
ASSERT_OFFSET(EmuellaJ2kJpxLayerV0, reserved_bytes, 107);
ASSERT_LAYOUT(EmuellaJ2kJpxMetadataV0, 80, 8);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, data_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, entity_count, 24);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, parent, 32);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, place_index, 40);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, place_header, 48);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, id, 56);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, box_type, 72);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, contents, 76);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, place, 77);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, has_parent, 78);
ASSERT_OFFSET(EmuellaJ2kJpxMetadataV0, reserved_byte, 79);
ASSERT_LAYOUT(EmuellaJ2kJpxPixelFormatV0, 6, 2);
ASSERT_OFFSET(EmuellaJ2kJpxPixelFormatV0, channel, 0);
ASSERT_OFFSET(EmuellaJ2kJpxPixelFormatV0, bits, 2);
ASSERT_OFFSET(EmuellaJ2kJpxPixelFormatV0, format, 4);
ASSERT_OFFSET(EmuellaJ2kJpxPixelFormatV0, reserved_byte, 5);
ASSERT_LAYOUT(EmuellaJ2kJpxRegistrationV0, 6, 2);
ASSERT_OFFSET(EmuellaJ2kJpxRegistrationV0, codestream, 0);
ASSERT_OFFSET(EmuellaJ2kJpxRegistrationV0, resolution_x, 2);
ASSERT_OFFSET(EmuellaJ2kJpxRegistrationV0, resolution_y, 3);
ASSERT_OFFSET(EmuellaJ2kJpxRegistrationV0, offset_x, 4);
ASSERT_OFFSET(EmuellaJ2kJpxRegistrationV0, offset_y, 5);
ASSERT_LAYOUT(EmuellaJ2kJpxRequirementV0, 48, 8);
ASSERT_OFFSET(EmuellaJ2kJpxRequirementV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxRequirementV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxRequirementV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxRequirementV0, mask, 16);
ASSERT_OFFSET(EmuellaJ2kJpxRequirementV0, vendor_id, 24);
ASSERT_OFFSET(EmuellaJ2kJpxRequirementV0, feature, 40);
ASSERT_OFFSET(EmuellaJ2kJpxRequirementV0, is_vendor, 42);
ASSERT_OFFSET(EmuellaJ2kJpxRequirementV0, reserved_bytes, 43);
ASSERT_LAYOUT(EmuellaJ2kJpxFrameOptionsV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFrameOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxFrameOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFrameOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxFrameOptionsV0, max_frame_instructions, 16);
ASSERT_OFFSET(EmuellaJ2kJpxFrameOptionsV0, max_frame_samples, 24);
ASSERT_OFFSET(EmuellaJ2kJpxFrameOptionsV0, max_held_samples, 32);
ASSERT_LAYOUT(EmuellaJ2kJpxFrameInfoV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFrameInfoV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kJpxFrameInfoV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kJpxFrameInfoV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kJpxFrameInfoV0, duration, 16);
ASSERT_OFFSET(EmuellaJ2kJpxFrameInfoV0, start, 24);
ASSERT_OFFSET(EmuellaJ2kJpxFrameInfoV0, has_duration, 32);
ASSERT_OFFSET(EmuellaJ2kJpxFrameInfoV0, has_start, 33);
ASSERT_OFFSET(EmuellaJ2kJpxFrameInfoV0, reserved_bytes, 34);

#define JPX_OK(call) assert((call) == EMUELLA_J2K_STATUS_OK)

/* All `count` entries of a list, in storage to free. */
#define JPX_LIST(type, name, count, call)                     \
  type *name = (type *)malloc(sizeof(type) * ((count) + 1));  \
  assert(name != NULL);                                       \
  JPX_OK(call)

/* `count` bytes that a function copies, in storage to free. */
#define JPX_BYTES(name, count, call) JPX_LIST(uint8_t, name, count, call)

#define JPX_PREFIX(value) \
  assert((value).struct_size == sizeof(value) && (value).abi_version == EMUELLA_J2K_ABI_VERSION && \
         (value).reserved == 0)

/* The options of the second answer: ICC profiles of any kind. */
static EmuellaJ2kIccOptionsV0 jpx_icc(void) {
  EmuellaJ2kIccOptionsV0 icc;
  ENCODE_INIT(icc);
  icc.any_profile_intent = EMUELLA_J2K_ICC_INTENT_MEDIA_RELATIVE_COLORIMETRIC;
  icc.black_point_compensation = 1;
  return icc;
}

static void jpx_hex(FILE *text, const uint8_t *bytes, size_t length) {
  fputc('x', text);
  for (size_t index = 0; index < length; ++index)
    fprintf(text, "%02x", bytes[index]);
}

/* The lines of a failure, which is destroyed. */
static void jpx_refused(FILE *text, EmuellaJ2kStatus status, EmuellaJ2kError *error) {
  assert(error != NULL && emuella_j2k_error_status(error) == status);
  uint8_t feature = 0;
  size_t length = 0;
  JPX_OK(emuella_j2k_error_unsupported_feature(error, &feature));
  JPX_OK(emuella_j2k_error_message_size(error, &length));
  JPX_BYTES(message, length, emuella_j2k_error_message_copy(error, message, length));
  fprintf(text, "refused %u %u %s\n", (unsigned)status, feature, (const char *)message);
  free(message);
  emuella_j2k_error_destroy(error);
}

/* The lines of an image, which is destroyed. */
static void jpx_image(FILE *text, EmuellaJ2kImage *image) {
  EmuellaJ2kImageInfoV0 info;
  uint8_t model = 0;
  assert(image != NULL);
  JPX_OK(emuella_j2k_image_info(image, &info, NULL));
  JPX_OK(emuella_j2k_image_color_model(image, &model, NULL));
  fprintf(text, "image %u %" PRIu32 " %" PRIu32 " %u\n", model, info.width, info.height,
          info.component_count);
  for (uint16_t index = 0; index < info.component_count; ++index) {
    EmuellaJ2kComponentInfoV0 component;
    JPX_OK(emuella_j2k_image_component_info_at(image, index, &component, NULL));
    size_t row = component.width * (size_t)(component.bits_per_sample > 8 ? 2 : 1);
    size_t length = row * component.height;
    JPX_BYTES(plane, length,
              emuella_j2k_image_copy_component(image, index, plane, length, row, NULL));
    fprintf(text, "plane %u %u ", component.bits_per_sample, component.is_signed);
    jpx_hex(text, plane, length);
    fputc('\n', text);
    free(plane);
  }
  emuella_j2k_image_destroy(image);
}

static void jpx_sets(FILE *text, const EmuellaJ2kJpxFile *file, size_t count) {
  JPX_LIST(EmuellaJ2kJpxInstructionSetV0, sets, count,
           emuella_j2k_jpx_file_instruction_set(file, 0, count, sets, NULL));
  for (size_t index = 0; index < count; ++index) {
    const EmuellaJ2kJpxInstructionSetV0 *set = &sets[index];
    JPX_PREFIX(*set);
    size_t length = set->reserved_message_bytes;
    JPX_BYTES(message, length,
              emuella_j2k_jpx_file_copy_reserved_message(file, index, message, length, NULL));
    fprintf(text, "set %zu %" PRIu32 " %u %u %.*s\n", set->instruction_count, set->tick,
            set->repeats, set->repeats_forever, (int)length, (const char *)message);
    free(message);
    JPX_LIST(EmuellaJ2kJpxInstructionV0, instructions, set->instruction_count,
             emuella_j2k_jpx_file_instruction(file, index, 0, set->instruction_count, instructions,
                                              NULL));
    for (size_t at = 0; at < set->instruction_count; ++at) {
      const EmuellaJ2kJpxInstructionV0 *one = &instructions[at];
      JPX_PREFIX(*one);
      fprintf(text, "instruction %" PRIu32 " %" PRIu32 " %" PRIu32 " %" PRIu32, one->x, one->y,
              one->width, one->height);
      fprintf(text, " %" PRIu32 " %" PRIu32 " %" PRIu32 " %" PRIu32, one->crop_x, one->crop_y,
              one->crop_width, one->crop_height);
      fprintf(text, " %" PRIu32 " %" PRIu32 " %u %u %u %u %u %u %u\n", one->life, one->next_use,
              one->has_size, one->has_crop, one->persists, one->waits, one->quarter_turns,
              one->flipped, one->is_reserved);
    }
    free(instructions);
  }
  free(sets);
}

static void jpx_extensions(FILE *text, const EmuellaJ2kJpxFile *file, size_t count) {
  JPX_LIST(EmuellaJ2kJpxExtensionV0, extensions, count,
           emuella_j2k_jpx_file_extension(file, 0, count, extensions, NULL));
  for (size_t index = 0; index < count; ++index) {
    const EmuellaJ2kJpxExtensionV0 *one = &extensions[index];
    JPX_PREFIX(*one);
    fprintf(text, "extension %zu %zu %zu %zu %zu %zu", one->first_codestream, one->first_layer,
            one->codestream_header_count, one->layer_header_count, one->group_count,
            one->thread_count);
    fprintf(text, " %" PRIu32 " %" PRIu32 " %" PRIu32 " %u %u\n", one->repetitions, one->frames,
            one->start, one->has_frames, one->has_start);
    JPX_LIST(EmuellaJ2kJpxGroupV0, groups, one->group_count,
             emuella_j2k_jpx_file_group(file, index, 0, one->group_count, groups, NULL));
    for (size_t at = 0; at < one->group_count; ++at) {
      JPX_PREFIX(groups[at]);
      fprintf(text, "group %zu %zu %zu %zu\n", groups[at].first_layer_header,
              groups[at].layer_header_count, groups[at].first_instruction_set,
              groups[at].instruction_set_count);
    }
    free(groups);
  }
  free(extensions);
}

static void jpx_file(FILE *text, const EmuellaJ2kJpxFile *file,
                     const EmuellaJ2kJpxFileInfoV0 *info) {
  JPX_PREFIX(*info);
  fprintf(text, "file %" PRIu64 " %" PRIu64 " %zu %zu %zu %zu %zu %zu", info->fully_understand,
          info->display, info->departure_count, info->compatible_brand_count,
          info->requirement_count, info->codestream_count, info->top_level_codestream_count,
          info->layer_count);
  fprintf(text, " %zu %zu %zu %zu %zu %zu %zu", info->base_layer_count,
          info->presentation_thread_count, info->extension_count, info->instruction_set_count,
          info->composition_instruction_set_count, info->data_reference_count,
          info->metadata_count);
  fprintf(text, " %" PRIu32 " %" PRIu32 " %" PRIu32 " ", info->minor_version,
          info->composition_width, info->composition_height);
  jpx_hex(text, info->brand, 4);
  fprintf(text, " %u %u %u ", info->has_composition, info->composition_repeats,
          info->composition_repeats_forever);
  size_t length = 4 * info->compatible_brand_count;
  JPX_BYTES(brands, length,
            emuella_j2k_jpx_file_copy_compatible_brands(file, brands, length, NULL));
  jpx_hex(text, brands, length);
  fputc('\n', text);
  free(brands);

  JPX_LIST(EmuellaJ2kJpxDepartureV0, departures, info->departure_count,
           emuella_j2k_jpx_file_departure(file, 0, info->departure_count, departures, NULL));
  for (size_t index = 0; index < info->departure_count; ++index) {
    const EmuellaJ2kJpxDepartureV0 *one = &departures[index];
    JPX_PREFIX(*one);
    length = one->message_bytes;
    JPX_BYTES(message, length,
              emuella_j2k_jpx_file_copy_departure_message(file, index, message, length, NULL));
    fprintf(text, "departure %" PRIu64 " %" PRIu64 " %u %u %.*s\n", one->offset, one->doubt,
            one->rule, one->has_doubt, (int)length, (const char *)message);
    free(message);
  }
  free(departures);

  JPX_LIST(EmuellaJ2kJpxRequirementV0, requirements, info->requirement_count,
           emuella_j2k_jpx_file_requirement(file, 0, info->requirement_count, requirements, NULL));
  for (size_t index = 0; index < info->requirement_count; ++index) {
    JPX_PREFIX(requirements[index]);
    fprintf(text, "requirement %" PRIu64 " ", requirements[index].mask);
    jpx_hex(text, requirements[index].vendor_id, 16);
    fprintf(text, " %u %u\n", requirements[index].feature, requirements[index].is_vendor);
  }
  free(requirements);

  JPX_LIST(EmuellaJ2kJpxDataReferenceV0, references, info->data_reference_count,
           emuella_j2k_jpx_file_data_reference(file, 0, info->data_reference_count, references,
                                               NULL));
  for (size_t index = 0; index < info->data_reference_count; ++index) {
    JPX_PREFIX(references[index]);
    length = references[index].data_bytes;
    JPX_BYTES(location, length,
              emuella_j2k_jpx_file_copy_data_reference(file, index, location, length, NULL));
    fprintf(text, "reference %.*s\n", (int)length, (const char *)location);
    free(location);
  }
  free(references);
  jpx_extensions(text, file, info->extension_count);
  jpx_sets(text, file, info->instruction_set_count);
}

static void jpx_codestream(FILE *text, const EmuellaJ2kJpxFile *file, size_t index) {
  EmuellaJ2kJpxCodestreamV0 info;
  JPX_OK(emuella_j2k_jpx_file_codestream(file, index, 1, &info, NULL));
  JPX_PREFIX(info);
  fprintf(text, "codestream %" PRIu64 " %" PRIu64 " %zu %zu %zu %" PRIu32 " %" PRIu32, info.offset,
          info.length, info.fragment_count, info.palette_bytes, info.component_mapping_count,
          info.width, info.height);
  fprintf(text, " %u %u %u %u %u %u %u", info.component_count, info.palette_entry_count,
          info.palette_column_count, info.kind, info.has_image_header,
          info.sample_format.bits_per_sample, info.sample_format.is_signed);
  fprintf(text, " %u %u %u %u %u\n", info.compression_type, info.unknown_color_space,
          info.intellectual_property, info.has_palette, info.has_component_mapping);

  JPX_LIST(EmuellaJ2kJpxFragmentV0, fragments, info.fragment_count,
           emuella_j2k_jpx_file_fragment(file, index, 0, info.fragment_count, fragments, NULL));
  for (size_t at = 0; at < info.fragment_count; ++at)
    fprintf(text, "fragment %" PRIu64 " %" PRIu32 " %u\n", fragments[at].offset,
            fragments[at].length, fragments[at].data_reference);
  free(fragments);
  JPX_LIST(EmuellaJ2kSampleFormatV0, formats, (size_t)info.component_count,
           emuella_j2k_jpx_file_component_format(file, index, 0, info.component_count, formats,
                                                 NULL));
  for (size_t at = 0; at < info.component_count; ++at)
    fprintf(text, "component %u %u\n", formats[at].bits_per_sample, formats[at].is_signed);
  free(formats);
  JPX_LIST(EmuellaJ2kSampleFormatV0, columns, (size_t)info.palette_column_count,
           emuella_j2k_jpx_file_palette_column(file, index, 0, info.palette_column_count, columns,
                                               NULL));
  for (size_t at = 0; at < info.palette_column_count; ++at)
    fprintf(text, "column %u %u\n", columns[at].bits_per_sample, columns[at].is_signed);
  free(columns);
  JPX_BYTES(palette, info.palette_bytes,
            emuella_j2k_jpx_file_copy_palette(file, index, palette, info.palette_bytes, NULL));
  if (info.has_palette) {
    fputs("palette ", text);
    jpx_hex(text, palette, info.palette_bytes);
    fputc('\n', text);
  }
  free(palette);
  JPX_LIST(EmuellaJ2kFileChannelSourceV0, mapping, info.component_mapping_count,
           emuella_j2k_jpx_file_component_mapping(file, index, 0, info.component_mapping_count,
                                                  mapping, NULL));
  for (size_t at = 0; at < info.component_mapping_count; ++at)
    fprintf(text, "mapping %u %u %u\n", mapping[at].component, mapping[at].column,
            mapping[at].kind);
  free(mapping);

  EmuellaJ2kEncoded *encoded = NULL;
  EmuellaJ2kError *error = NULL;
  EmuellaJ2kStatus status = emuella_j2k_jpx_file_read_codestream(file, index, &encoded, &error);
  if (status != EMUELLA_J2K_STATUS_OK) {
    assert(encoded == NULL);
    jpx_refused(text, status, error);
    return;
  }
  size_t length = 0;
  JPX_OK(emuella_j2k_encoded_size(encoded, &length, NULL));
  JPX_BYTES(bytes, length, emuella_j2k_encoded_copy(encoded, bytes, length, NULL));
  fputs("bytes ", text);
  jpx_hex(text, bytes, length);
  fputc('\n', text);
  free(bytes);
  emuella_j2k_encoded_destroy(encoded);
}

static void jpx_grid(FILE *text, const EmuellaJ2kGridResolutionV0 *grid) {
  fprintf(text, " %u %u %u %u %d %d", grid->vertical_numerator, grid->vertical_denominator,
          grid->horizontal_numerator, grid->horizontal_denominator, grid->vertical_exponent,
          grid->horizontal_exponent);
}

static void jpx_layer(FILE *text, const EmuellaJ2kJpxFile *file, size_t index) {
  EmuellaJ2kJpxLayerV0 info;
  JPX_OK(emuella_j2k_jpx_file_layer(file, index, 1, &info, NULL));
  JPX_PREFIX(info);
  fprintf(text, "layer %zu %zu %zu %zu %zu %zu", info.codestream_count, info.color_count,
          info.channel_definition_count, info.registration_count, info.pixel_format_count,
          info.chroma_key_bytes);
  jpx_grid(text, &info.capture_resolution);
  jpx_grid(text, &info.default_display_resolution);
  fprintf(text, " %u %u %u %u %u %u %u %u %u\n", info.grid_x, info.grid_y, info.opacity,
          info.chroma_key_channels, info.has_channel_definitions, info.has_registration,
          info.has_pixel_formats, info.has_capture_resolution,
          info.has_default_display_resolution);

  JPX_LIST(size_t, codestreams, info.codestream_count,
           emuella_j2k_jpx_file_layer_codestream(file, index, 0, info.codestream_count,
                                                 codestreams, NULL));
  for (size_t at = 0; at < info.codestream_count; ++at)
    fprintf(text, "of %zu\n", codestreams[at]);
  free(codestreams);
  JPX_LIST(EmuellaJ2kJpxColorV0, colors, info.color_count,
           emuella_j2k_jpx_file_color(file, index, 0, info.color_count, colors, NULL));
  for (size_t at = 0; at < info.color_count; ++at) {
    const EmuellaJ2kJpxColorV0 *color = &colors[at];
    JPX_PREFIX(*color);
    JPX_BYTES(data, color->data_bytes,
              emuella_j2k_jpx_file_copy_color(file, index, at, data, color->data_bytes, NULL));
    fprintf(text, "color %zu ", color->data_bytes);
    jpx_hex(text, color->vendor_id, 16);
    fprintf(text, " %" PRIu32 " %u %u %u %u %d %u %u ", color->space, color->primaries,
            color->transfer, color->matrix, color->method, color->precedence,
            color->approximation, color->full_range);
    jpx_hex(text, data, color->data_bytes);
    fputc('\n', text);
    free(data);
  }
  free(colors);
  JPX_LIST(EmuellaJ2kFileChannelDefinitionV0, channels, info.channel_definition_count,
           emuella_j2k_jpx_file_channel_definition(file, index, 0, info.channel_definition_count,
                                                   channels, NULL));
  for (size_t at = 0; at < info.channel_definition_count; ++at)
    fprintf(text, "channel %u %u %u\n", channels[at].channel, channels[at].kind,
            channels[at].association);
  free(channels);
  JPX_BYTES(key, info.chroma_key_bytes,
            emuella_j2k_jpx_file_copy_chroma_key(file, index, key, info.chroma_key_bytes, NULL));
  fputs("key ", text);
  jpx_hex(text, key, info.chroma_key_bytes);
  fputc('\n', text);
  free(key);
  JPX_LIST(EmuellaJ2kJpxRegistrationV0, registered, info.registration_count,
           emuella_j2k_jpx_file_registration(file, index, 0, info.registration_count, registered,
                                             NULL));
  for (size_t at = 0; at < info.registration_count; ++at)
    fprintf(text, "registered %u %u %u %u %u\n", registered[at].codestream,
            registered[at].resolution_x, registered[at].resolution_y, registered[at].offset_x,
            registered[at].offset_y);
  free(registered);
  JPX_LIST(EmuellaJ2kJpxPixelFormatV0, formats, info.pixel_format_count,
           emuella_j2k_jpx_file_pixel_format(file, index, 0, info.pixel_format_count, formats,
                                             NULL));
  for (size_t at = 0; at < info.pixel_format_count; ++at)
    fprintf(text, "pixel %u %u %u\n", formats[at].channel, formats[at].bits, formats[at].format);
  free(formats);

  const EmuellaJ2kIccOptionsV0 icc = jpx_icc();
  for (int any = 0; any < 2; ++any) {
    EmuellaJ2kImage *image = NULL;
    EmuellaJ2kError *error = NULL;
    EmuellaJ2kStatus status = emuella_j2k_jpx_file_decode_layer(
        file, index, NULL, any ? &icc : NULL, &image, &error);
    if (status == EMUELLA_J2K_STATUS_OK) {
      jpx_image(text, image);
    } else {
      assert(image == NULL);
      jpx_refused(text, status, error);
    }
  }
}

static void jpx_metadata(FILE *text, const EmuellaJ2kJpxFile *file, size_t index) {
  EmuellaJ2kJpxMetadataV0 info;
  JPX_OK(emuella_j2k_jpx_file_metadata(file, index, 1, &info, NULL));
  JPX_PREFIX(info);
  fprintf(text, "metadata %zu %zu %zu %zu %zu ", info.data_bytes, info.entity_count, info.parent,
          info.place_index, info.place_header);
  jpx_hex(text, info.id, 16);
  fputc(' ', text);
  jpx_hex(text, info.box_type, 4);
  fprintf(text, " %u %u %u ", info.contents, info.place, info.has_parent);
  JPX_BYTES(data, info.data_bytes,
            emuella_j2k_jpx_file_copy_metadata(file, index, 1, data, info.data_bytes, NULL));
  jpx_hex(text, data, info.data_bytes);
  fputc('\n', text);
  free(data);
  for (uint32_t repetition = 0; repetition < 3; ++repetition) {
    EmuellaJ2kJpxEntityV0 entities[8];
    assert(info.entity_count <= 8);
    if (emuella_j2k_jpx_file_entities(file, index, repetition, 0, info.entity_count, entities,
                                      NULL) != EMUELLA_J2K_STATUS_OK) {
      fputs("entities none\n", text);
      continue;
    }
    for (size_t at = 0; at < info.entity_count; ++at)
      fprintf(text, "entity %" PRIu32 " %u\n", entities[at].number, entities[at].kind);
  }
}

static void jpx_thread(FILE *text, const EmuellaJ2kJpxFile *file, size_t thread,
                       const EmuellaJ2kIccOptionsV0 *icc) {
  fprintf(text, "thread %zu\n", thread);
  EmuellaJ2kJpxFrames *frames = NULL;
  EmuellaJ2kError *error = NULL;
  EmuellaJ2kStatus status =
      emuella_j2k_jpx_frames_create(file, thread, NULL, icc, NULL, &frames, &error);
  if (status != EMUELLA_J2K_STATUS_OK) {
    assert(frames == NULL);
    jpx_refused(text, status, error);
    return;
  }
  bool ended = false;
  for (int picture = 0; picture < 12 && !ended; ++picture) {
    EmuellaJ2kImage *image = NULL;
    EmuellaJ2kJpxFrameInfoV0 info;
    status = emuella_j2k_jpx_frames_next(frames, &image, &info, &error);
    if (status != EMUELLA_J2K_STATUS_OK) {
      assert(image == NULL);
      jpx_refused(text, status, error);
      error = NULL;
    } else if (image != NULL) {
      JPX_PREFIX(info);
      fprintf(text, "picture %" PRIu64 " %" PRIu64 " %u %u\n", info.duration, info.start,
              info.has_duration, info.has_start);
      jpx_image(text, image);
    } else {
      assert(info.struct_size == 0);
      ended = true;
    }
  }
  fputs(ended ? "end\n" : "more\n", text);
  emuella_j2k_jpx_frames_destroy(frames);
}

static EmuellaJ2kJpxFile *jpx_open(const uint8_t *bytes, size_t length,
                                   EmuellaJ2kJpxFileInfoV0 *info) {
  struct FileSource context = {{bytes, length}, 0, NULL};
  EmuellaJ2kSourceV0 source = file_source(&context);
  EmuellaJ2kJpxFile *file = NULL;
  EmuellaJ2kError *error = NULL;
  JPX_OK(emuella_j2k_jpx_file_create_positioned(&source, NULL, &file, info, &error));
  assert(file != NULL && error == NULL && context.read == length);
  return file;
}

/* All that was written to a temporary file, which this closes. Such a file is
 * binary, so no line ending changes. */
static char *jpx_text(FILE *text, size_t *length) {
  assert(!ferror(text) && fseek(text, 0, SEEK_END) == 0);
  long end = ftell(text);
  assert(end > 0 && fseek(text, 0, SEEK_SET) == 0);
  char *bytes = (char *)malloc((size_t)end);
  assert(bytes != NULL);
  assert(fread(bytes, 1, (size_t)end, text) == (size_t)end);
  assert(fclose(text) == 0);
  *length = (size_t)end;
  return bytes;
}

/* Compare what was written with the answers of the facade. */
static void jpx_same_text(const char *name, const char *actual, size_t actual_length,
                          const uint8_t *expected, size_t expected_length) {
  size_t line = 0, at = 0;
  while (at < actual_length && at < expected_length && (uint8_t)actual[at] == expected[at])
    line += actual[at++] == '\n';
  if (at != actual_length || at != expected_length)
    fprintf(stderr, "%s differs at line %zu\n", name, line + 1);
  assert(at == actual_length && at == expected_length);
}

/* Every description, codestream, layer and picture is what the facade says. */
static void test_jpx_answers(const char *directory, const char *name) {
  char path[64];
  size_t length = 0, expected_length = 0, actual_length = 0;
  assert(snprintf(path, sizeof(path), "jpx-%s.jpx", name) > 0);
  uint8_t *bytes = general_read_file(directory, path, &length);
  assert(snprintf(path, sizeof(path), "jpx-%s.answers", name) > 0);
  uint8_t *expected = general_read_file(directory, path, &expected_length);
  EmuellaJ2kJpxFileInfoV0 info;
  EmuellaJ2kJpxFile *file = jpx_open(bytes, length, &info);
  /* The handle owns what it read. */
  free(bytes);

  FILE *text = tmpfile();
  assert(text != NULL);
  jpx_file(text, file, &info);
  for (size_t index = 0; index < info.codestream_count; ++index)
    jpx_codestream(text, file, index);
  for (size_t index = 0; index < info.layer_count; ++index)
    jpx_layer(text, file, index);
  for (size_t index = 0; index < info.metadata_count; ++index)
    jpx_metadata(text, file, index);
  const EmuellaJ2kIccOptionsV0 icc = jpx_icc();
  for (size_t thread = 0; thread <= info.presentation_thread_count + 1; ++thread) {
    jpx_thread(text, file, thread, NULL);
    jpx_thread(text, file, thread, &icc);
  }
  char *actual = jpx_text(text, &actual_length);
  jpx_same_text(name, actual, actual_length, expected, expected_length);
  free(actual);
  free(expected);
  emuella_j2k_jpx_file_destroy(file);
}

/* The last of billions of layers is described without the layers before it. */
static void test_jpx_many_layers(const char *directory) {
  size_t length = 0, expected_length = 0, actual_length = 0;
  uint8_t *bytes = general_read_file(directory, "jpx-many_layers.jpx", &length);
  uint8_t *expected = general_read_file(directory, "jpx-many_layers.answers", &expected_length);
  EmuellaJ2kJpxFileInfoV0 info;
  EmuellaJ2kJpxFile *file = jpx_open(bytes, length, &info);
  free(bytes);
  assert(info.layer_count > UINT32_MAX);
  FILE *text = tmpfile();
  assert(text != NULL);
  jpx_layer(text, file, info.layer_count - 1);
  char *actual = jpx_text(text, &actual_length);
  jpx_same_text("many_layers", actual, actual_length, expected, expected_length);
  free(actual);
  free(expected);
  emuella_j2k_jpx_file_destroy(file);
}

/* The limits that a caller sets, and what is left after a refusal. */
static void test_jpx_refusals(const char *directory) {
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "jpx-presented.jpx", &length);
  struct FileSource context = {{bytes, length}, 0, NULL};
  EmuellaJ2kSourceV0 source = file_source(&context);
  EmuellaJ2kJpxFileOptionsV0 options;
  ENCODE_INIT(options);
  options.max_file_bytes = length - 1;
  EmuellaJ2kJpxFile *file = NULL;
  EmuellaJ2kJpxFileInfoV0 info;
  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_jpx_file_create_positioned(&source, &options, &file, &info, &error) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(file == NULL && error != NULL && context.read == 0 && info.struct_size == 0);
  emuella_j2k_error_destroy(error);
  error = NULL;
  options.max_file_bytes = 0;
  options.max_boxes = 3;
  assert(emuella_j2k_jpx_file_create_positioned(&source, &options, &file, &info, NULL) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(emuella_j2k_jpx_file_create_positioned(NULL, NULL, &file, &info, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  file = jpx_open(bytes, length, &info);

  /* A list gives every entry that is asked for, or none. */
  EmuellaJ2kJpxLayerV0 layer;
  memset(&layer, 0, sizeof(layer));
  assert(emuella_j2k_jpx_file_layer(file, info.layer_count, 1, &layer, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(emuella_j2k_jpx_file_layer(file, 1, SIZE_MAX, &layer, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(layer.struct_size == 0);
  JPX_OK(emuella_j2k_jpx_file_layer(file, info.layer_count, 0, NULL, NULL));
  uint8_t brand[4] = {0, 0, 0, 0};
  assert(emuella_j2k_jpx_file_copy_compatible_brands(file, brand, 3, NULL) ==
         EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(brand[0] == 0);

  EmuellaJ2kJpxDecodeOptionsV0 decode;
  ENCODE_INIT(decode);
  decode.max_output_samples = 5;
  EmuellaJ2kImage *image = NULL;
  assert(emuella_j2k_jpx_file_decode_layer(file, 0, &decode, NULL, &image, NULL) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(image == NULL);
  decode.max_output_samples = 6;
  JPX_OK(emuella_j2k_jpx_file_decode_layer(file, 0, &decode, NULL, &image, NULL));

  /* Pictures outlive the file. */
  EmuellaJ2kJpxFrameOptionsV0 limits;
  ENCODE_INIT(limits);
  limits.max_frame_samples = 1;
  EmuellaJ2kJpxFrames *limited = NULL, *frames = NULL;
  JPX_OK(emuella_j2k_jpx_frames_create(file, 0, NULL, NULL, &limits, &limited, NULL));
  JPX_OK(emuella_j2k_jpx_frames_create(file, 0, NULL, NULL, NULL, &frames, NULL));
  emuella_j2k_jpx_file_destroy(file);
  emuella_j2k_image_destroy(image);
  free(bytes);
  EmuellaJ2kJpxFrameInfoV0 frame;
  assert(emuella_j2k_jpx_frames_next(limited, &image, &frame, NULL) ==
         EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
  assert(image == NULL && frame.struct_size == 0);
  JPX_OK(emuella_j2k_jpx_frames_next(limited, &image, &frame, NULL));
  assert(image == NULL);
  JPX_OK(emuella_j2k_jpx_frames_next(frames, &image, &frame, NULL));
  assert(image != NULL && frame.struct_size == sizeof(frame));
  emuella_j2k_jpx_frames_destroy(limited);
  emuella_j2k_jpx_frames_destroy(frames);
  emuella_j2k_image_destroy(image);
  emuella_j2k_jpx_frames_destroy(NULL);
  emuella_j2k_jpx_file_destroy(NULL);
}

/* An ordinary JP2 read sees the first codestream as components. The JPX
 * reader can choose the second layer of the very same file. */
static void test_jpx_ordinary_boundary(const char *directory) {
  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "jpx-two-images.jpx", &length);
  struct FileSource context = {{bytes, length}, 0, NULL};
  EmuellaJ2kSourceV0 source = file_source(&context);
  uint8_t pixels[6];
  EmuellaJ2kImage *image = NULL;
  for (int positioned = 0; positioned <= 1; ++positioned) {
    EmuellaJ2kContainerDecoder *decoder = NULL;
    if (positioned)
      JPX_OK(emuella_j2k_container_decoder_create_positioned(&source, NULL, NULL, &decoder, NULL));
    else
      JPX_OK(emuella_j2k_container_decoder_create(&source, NULL, &decoder, NULL));
    size_t at_open = context.read;
    EmuellaJ2kContainerInfoV0 info;
    JPX_OK(emuella_j2k_container_decoder_info(decoder, &info, NULL));
    assert(info.format == EMUELLA_J2K_FORMAT_JP2 && info.codestream_count == 2);
    /* Memory inspection can classify the first image as supported. Rendering
     * checks the whole file, as positioned inspection already does. */
    assert(info.support == (positioned ? EMUELLA_J2K_SUPPORT_UNSUPPORTED
                                       : EMUELLA_J2K_SUPPORT_SUPPORTED));
    assert(info.unsupported_feature == (positioned ? EMUELLA_J2K_FEATURE_CONTAINER_BOX
                                                   : EMUELLA_J2K_FEATURE_NONE));
    EmuellaJ2kContainerFileTypeV0 type;
    JPX_OK(emuella_j2k_container_decoder_file_type(decoder, &type, NULL));
    assert(memcmp(type.brand, "jpx ", 4) == 0 && type.compatible_brand_count == 2);
    uint8_t list[8];
    JPX_OK(emuella_j2k_container_decoder_copy_compatible_brands(decoder, list, sizeof(list), NULL));
    assert(memcmp(list, "jp2 jpx ", sizeof(list)) == 0 && context.read == at_open);

    EmuellaJ2kContainerDecodeRequestV0 request;
    ENCODE_INIT(request);
    request.max_threads = 1;
    EmuellaJ2kRenderedShapeV0 shape;
    EmuellaJ2kError *error = NULL;
    assert(emuella_j2k_container_decoder_rendered_shape(decoder, &shape, &error) ==
           EMUELLA_J2K_STATUS_UNSUPPORTED);
    assert(container_take_feature(error, EMUELLA_J2K_STATUS_UNSUPPORTED) ==
           EMUELLA_J2K_FEATURE_CONTAINER_BOX);
    assert(emuella_j2k_container_decode(decoder, &request, &image, &error) ==
           EMUELLA_J2K_STATUS_UNSUPPORTED);
    assert(image == NULL);
    assert(container_take_feature(error, EMUELLA_J2K_STATUS_UNSUPPORTED) ==
           EMUELLA_J2K_FEATURE_CONTAINER_BOX);
    request.mode = EMUELLA_J2K_DECODE_MODE_COMPONENTS;
    JPX_OK(emuella_j2k_container_decode(decoder, &request, &image, NULL));
    JPX_OK(emuella_j2k_image_copy(image, pixels, sizeof(pixels), 3, NULL));
    for (size_t at = 0; at < sizeof(pixels); ++at)
      assert(pixels[at] == 11);
    emuella_j2k_image_destroy(image);
    emuella_j2k_container_decoder_destroy(decoder);
  }

  EmuellaJ2kJpxFileInfoV0 info;
  EmuellaJ2kJpxFile *file = jpx_open(bytes, length, &info);
  free(bytes);
  assert(info.codestream_count == 2 && info.layer_count == 2);
  JPX_OK(emuella_j2k_jpx_file_decode_layer(file, 1, NULL, NULL, &image, NULL));
  JPX_OK(emuella_j2k_image_copy(image, pixels, sizeof(pixels), 3, NULL));
  for (size_t at = 0; at < sizeof(pixels); ++at)
    assert(pixels[at] == 82);
  emuella_j2k_image_destroy(image);
  emuella_j2k_jpx_file_destroy(file);
}

static void test_jpx(const char *directory) {
  static const char *const names[] = {
      "any_icc",
      "baseline_fragment_order",
      "baseline_header_position",
      "cmyk",
      "cross_reference_place",
      "described",
      "elsewhere",
      "extension_metadata_place",
      "fragments_listed",
      "in_doubt",
      "jp2_too",
      "minor_version",
      "pieces",
      "presented",
      "requirements_after_file_type",
      "stages",
      "still",
  };
  for (size_t index = 0; index < sizeof(names) / sizeof(names[0]); ++index)
    test_jpx_answers(directory, names[index]);
  test_jpx_ordinary_boundary(directory);
  test_jpx_many_layers(directory);
  test_jpx_refusals(directory);
}
