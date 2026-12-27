#include "emuella_j2k.h"

#include <assert.h>
#include <stddef.h>
#include <stdint.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <string.h>
#include <threads.h>

#define ASSERT_LAYOUT(type, size, alignment) \
  _Static_assert(sizeof(type) == size, #type " size"); \
  _Static_assert(_Alignof(type) == alignment, #type " alignment")
#define ASSERT_OFFSET(type, field, offset) \
  _Static_assert(offsetof(type, field) == offset, #type "." #field " offset")

ASSERT_LAYOUT(EmuellaJ2kSourceV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kSourceV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kSourceV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kSourceV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kSourceV0, length, 16);
ASSERT_OFFSET(EmuellaJ2kSourceV0, context, 24);
ASSERT_OFFSET(EmuellaJ2kSourceV0, read_at, 32);
ASSERT_LAYOUT(EmuellaJ2kSourceIndexOptionsV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kSourceIndexOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kSourceIndexOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kSourceIndexOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kSourceIndexOptionsV0, max_header_bytes, 16);
ASSERT_OFFSET(EmuellaJ2kSourceIndexOptionsV0, max_markers, 24);
ASSERT_OFFSET(EmuellaJ2kSourceIndexOptionsV0, max_tile_parts, 28);

ASSERT_LAYOUT(EmuellaJ2kImageInfoV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, width, 16);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, height, 20);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, component_count, 24);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, bits_per_sample, 26);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, is_signed, 27);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, byte_order, 28);
ASSERT_OFFSET(EmuellaJ2kImageInfoV0, reserved_bytes, 29);

ASSERT_LAYOUT(EmuellaJ2kComponentInfoV0, 40, 8);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, source_component, 16);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, bits_per_sample, 18);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, is_signed, 19);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, byte_order, 20);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, horizontal_separation, 21);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, vertical_separation, 22);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, reserved_byte, 23);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, width, 24);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, height, 28);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, x_origin, 32);
ASSERT_OFFSET(EmuellaJ2kComponentInfoV0, y_origin, 36);

ASSERT_LAYOUT(EmuellaJ2kDecodeRequestV0, 48, 8);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, component, 16);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, max_quality_layers, 18);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, x, 20);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, y, 24);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, width, 28);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, height, 32);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, discard_levels, 36);
ASSERT_OFFSET(EmuellaJ2kDecodeRequestV0, reserved_bytes, 37);

ASSERT_LAYOUT(EmuellaJ2kDecodeComponentsRequestV0, 56, 8);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, component_count, 16);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, max_quality_layers, 18);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, components, 20);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, x, 28);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, y, 32);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, width, 36);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, height, 40);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, discard_levels, 44);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, collect_work, 45);
ASSERT_OFFSET(EmuellaJ2kDecodeComponentsRequestV0, reserved_bytes, 46);

ASSERT_LAYOUT(EmuellaJ2kGeneralDecodeRequestV0, 96, 8);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, window, 16);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, discard_levels, 17);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, component_domain, 18);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, reserved_byte, 19);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, component_count, 20);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, max_quality_layers, 22);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, components, 24);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, x, 56);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, y, 60);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, width, 64);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, height, 68);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, tile_x, 72);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, tile_y, 76);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, max_threads, 80);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, reserved_word, 84);
ASSERT_OFFSET(EmuellaJ2kGeneralDecodeRequestV0, max_output_samples, 88);

ASSERT_LAYOUT(EmuellaJ2kContainerOptionsV0, 24, 8);
ASSERT_OFFSET(EmuellaJ2kContainerOptionsV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kContainerOptionsV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kContainerOptionsV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kContainerOptionsV0, max_file_bytes, 16);

ASSERT_LAYOUT(EmuellaJ2kGridResolutionV0, 16, 2);
ASSERT_OFFSET(EmuellaJ2kGridResolutionV0, vertical_numerator, 0);
ASSERT_OFFSET(EmuellaJ2kGridResolutionV0, vertical_denominator, 2);
ASSERT_OFFSET(EmuellaJ2kGridResolutionV0, horizontal_numerator, 4);
ASSERT_OFFSET(EmuellaJ2kGridResolutionV0, horizontal_denominator, 6);
ASSERT_OFFSET(EmuellaJ2kGridResolutionV0, vertical_exponent, 8);
ASSERT_OFFSET(EmuellaJ2kGridResolutionV0, horizontal_exponent, 9);
ASSERT_OFFSET(EmuellaJ2kGridResolutionV0, reserved_bytes, 10);

ASSERT_LAYOUT(EmuellaJ2kContainerInfoV0, 64, 8);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, format, 16);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, support, 17);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, unsupported_feature, 18);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, has_capture_resolution, 19);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, has_display_resolution, 20);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, reserved_bytes, 21);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, codestream_count, 24);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, reserved_word, 28);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, capture, 32);
ASSERT_OFFSET(EmuellaJ2kContainerInfoV0, display, 48);

ASSERT_LAYOUT(EmuellaJ2kRenderedShapeV0, 32, 8);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, width, 16);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, height, 20);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, codestream_components, 24);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, colour_channels, 26);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, output_components, 28);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, color_model, 30);
ASSERT_OFFSET(EmuellaJ2kRenderedShapeV0, reserved_byte, 31);

ASSERT_LAYOUT(EmuellaJ2kContainerDecodeRequestV0, 96, 8);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, window, 16);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, discard_levels, 17);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, component_domain, 18);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, mode, 19);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, component_count, 20);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, max_quality_layers, 22);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, components, 24);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, x, 56);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, y, 60);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, width, 64);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, height, 68);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, tile_x, 72);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, tile_y, 76);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, max_threads, 80);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, reserved_word, 84);
ASSERT_OFFSET(EmuellaJ2kContainerDecodeRequestV0, max_output_samples, 88);

ASSERT_LAYOUT(EmuellaJ2kDecodeWorkV0, 176, 8);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, struct_size, 0);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, abi_version, 8);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, reserved, 12);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, preparation_count, 16);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, code_blocks_decoded, 24);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, tier1_coefficients, 32);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, dwt_samples, 40);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, synthesis_coefficients_loaded, 48);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, synthesis_horizontal_values, 56);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, synthesis_vertical_values, 64);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, synthesis_lifting_updates, 72);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, synthesis_output_samples, 80);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, windowed_synthesis_component_tiles, 88);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, full_synthesis_component_tiles, 96);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, output_allocation_bytes, 104);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, output_capacity_bytes, 112);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, coefficient_capacity, 120);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, segment_capacity, 128);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, transform_capacity, 136);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, full_coefficient_plane_capacity, 144);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, full_transform_scratch_capacity, 152);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, output_allocation_count, 160);
ASSERT_OFFSET(EmuellaJ2kDecodeWorkV0, workspace_retained_heap_bytes, 168);

#include "multi-component.h"
#include "general.h"
#include "container.h"
#include "encode.h"
#include "encode_part2.h"
#include "files.h"
#include "jpx.h"
#include "jpx_write.h"
#include "mj2.h"
#include "mj2_write.h"

static const uint8_t CODESTREAM[] = {
    0xff, 0x4f, 0xff, 0x51, 0x00, 0x29, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04,
    0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x07, 0x01, 0x01, 0xff, 0x52, 0x00,
    0x0c, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x04, 0x04, 0x00, 0x01, 0xff,
    0x5c, 0x00, 0x04, 0x40, 0x40, 0xff, 0x90, 0x00, 0x0a, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x20, 0x00, 0x01, 0xff, 0x93, 0xdf, 0x80, 0x78, 0x12, 0x0b,
    0xd3, 0x5f, 0x4b, 0x93, 0x20, 0x7d, 0xb9, 0xec, 0x3b, 0xc2, 0x15, 0xc0,
    0x37, 0xff, 0xd9,
};

typedef struct SourceContext {
  const uint8_t *bytes;
  size_t length;
  atomic_bool concurrent_mode;
  atomic_int barrier_entries;
  atomic_int active_callbacks;
  atomic_bool overlap_observed;
} SourceContext;

static EmuellaJ2kStatus read_at(void *opaque, uint64_t offset,
                                uint8_t *destination, size_t length) {
  SourceContext *context = (SourceContext *)opaque;
  int previous_active = atomic_fetch_add(&context->active_callbacks, 1);
  if (previous_active != 0) {
    atomic_store(&context->overlap_observed, true);
  }
  if (atomic_load(&context->concurrent_mode)) {
    int ticket = atomic_fetch_add(&context->barrier_entries, 1);
    if (ticket < 2) {
      while (atomic_load(&context->barrier_entries) < 2) {
        thrd_yield();
      }
    }
  }
  if (offset > context->length || length > context->length - (size_t)offset) {
    atomic_fetch_sub(&context->active_callbacks, 1);
    return 99;
  }
  memcpy(destination, context->bytes + (size_t)offset, length);
  atomic_fetch_sub(&context->active_callbacks, 1);
  return EMUELLA_J2K_STATUS_OK;
}

typedef struct ConcurrentDecode {
  EmuellaJ2kDecoder *decoder;
  EmuellaJ2kWorkspace *workspace;
  EmuellaJ2kDecodeComponentsRequestV0 request;
  EmuellaJ2kStatus status;
  EmuellaJ2kImage *image;
  uint8_t samples[4];
} ConcurrentDecode;

static int decode_concurrently(void *opaque) {
  ConcurrentDecode *decode = (ConcurrentDecode *)opaque;
  decode->status = emuella_j2k_decode_components_region(
      decode->decoder, decode->workspace, &decode->request, &decode->image, NULL);
  if (decode->status == EMUELLA_J2K_STATUS_OK) {
    decode->status = emuella_j2k_image_copy(
        decode->image, decode->samples, sizeof(decode->samples), 2, NULL);
  }
  return 0;
}

#include "concurrent.h"

int main(int argc, char **argv) {
  assert(argc == 3);
  test_multi_component(argv[1], 0);
  test_multi_component(argv[1], 1);
  test_general(argv[2]);
  test_container(argv[2]);
  test_shared_decoders(argv[2]);
  test_encode(argv[2]);
  test_encode_part2(argv[2]);
  test_files(argv[2]);
  test_jpx(argv[2]);
  test_jpx_write(argv[2]);
  test_mj2(argv[2]);
  test_mj2_write(argv[2]);
  assert(emuella_j2k_abi_version() == EMUELLA_J2K_ABI_VERSION);
  assert(strcmp(emuella_j2k_package_version(), "0.1.0") == 0);
  SourceContext source_context;
  source_context.bytes = CODESTREAM;
  source_context.length = sizeof(CODESTREAM);
  atomic_init(&source_context.concurrent_mode, false);
  atomic_init(&source_context.barrier_entries, 0);
  atomic_init(&source_context.active_callbacks, 0);
  atomic_init(&source_context.overlap_observed, false);
  EmuellaJ2kSourceV0 source = {
      sizeof(source), EMUELLA_J2K_ABI_VERSION, 0, sizeof(CODESTREAM),
      &source_context, read_at,
  };
  EmuellaJ2kDecoder *decoder = NULL;
  EmuellaJ2kSourceIndexOptionsV0 index_options = {
      sizeof(index_options), EMUELLA_J2K_ABI_VERSION, 0, 16 * 1024 * 1024, 65536, 65536};
  assert(emuella_j2k_decoder_create_indexed(&source, &index_options, &decoder, NULL) == EMUELLA_J2K_STATUS_OK);
  EmuellaJ2kInspection *inspection = NULL;
  assert(emuella_j2k_decoder_inspect(decoder, &inspection, NULL) == EMUELLA_J2K_STATUS_OK);
  EmuellaJ2kImageInfoV0 info = {0};
  assert(emuella_j2k_inspection_image_info(inspection, &info, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(info.width == 4 && info.height == 4 && info.component_count == 1);
  EmuellaJ2kComponentInfoV0 component = {0};
  assert(emuella_j2k_inspection_component_info(inspection, 0, &component, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(component.width == 4 && component.height == 4 && component.bits_per_sample == 8);

  EmuellaJ2kError *error = NULL;
  assert(emuella_j2k_inspection_component_info(inspection, 1, &component, &error) == EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  size_t message_size = 0;
  assert(emuella_j2k_error_status(error) == EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
  assert(emuella_j2k_error_message_size(error, &message_size) == EMUELLA_J2K_STATUS_OK);
  char message[128];
  assert(message_size <= sizeof(message));
  assert(emuella_j2k_error_message_copy(error, (uint8_t *)message, sizeof(message)) == EMUELLA_J2K_STATUS_OK);
  assert(strstr(message, "out of bounds") != NULL);
  emuella_j2k_error_destroy(error);

  EmuellaJ2kWorkspace *workspace = NULL;
  assert(emuella_j2k_workspace_create(&workspace, NULL) == EMUELLA_J2K_STATUS_OK);
  EmuellaJ2kDecodeRequestV0 request = {
      sizeof(request), EMUELLA_J2K_ABI_VERSION, 0, 0, 0, 1, 1, 2, 2, 0, {0},
  };
  EmuellaJ2kImage *image = NULL;
  assert(emuella_j2k_decode_component_region(decoder, workspace, &request, &image, NULL) == EMUELLA_J2K_STATUS_OK);
  EmuellaJ2kComponentInfoV0 decoded_component = {0};
  assert(emuella_j2k_image_component_info(image, &decoded_component, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(decoded_component.source_component == request.component);
  assert(decoded_component.width == 2 && decoded_component.height == 2);
  assert(decoded_component.x_origin == 1 && decoded_component.y_origin == 1);
  uint8_t samples[5];
  memset(samples, 0xa5, sizeof(samples));
  assert(emuella_j2k_image_copy(image, samples, sizeof(samples), 3, NULL) == EMUELLA_J2K_STATUS_OK);
  assert(samples[0] == 5 && samples[1] == 6 && samples[2] == 0xa5);
  assert(samples[3] == 9 && samples[4] == 10);
  emuella_j2k_image_destroy(image);
  emuella_j2k_workspace_destroy(workspace);

  EmuellaJ2kWorkspace *concurrent_workspaces[2] = {NULL, NULL};
  for (size_t index = 0; index < 2; ++index) {
    assert(emuella_j2k_workspace_create(&concurrent_workspaces[index], NULL) ==
           EMUELLA_J2K_STATUS_OK);
  }
  ConcurrentDecode decodes[2] = {0};
  for (size_t index = 0; index < 2; ++index) {
    decodes[index].decoder = decoder;
    decodes[index].workspace = concurrent_workspaces[index];
    decodes[index].request.struct_size = sizeof(EmuellaJ2kDecodeComponentsRequestV0);
    decodes[index].request.component_count = 1;
    decodes[index].request.x = 1; decodes[index].request.y = 1;
    decodes[index].request.width = 2; decodes[index].request.height = 2;
    decodes[index].request.collect_work = 1;
  }
  atomic_store(&source_context.concurrent_mode, true);
  thrd_t threads[2];
  assert(thrd_create(&threads[0], decode_concurrently, &decodes[0]) == thrd_success);
  assert(thrd_create(&threads[1], decode_concurrently, &decodes[1]) == thrd_success);
  for (size_t index = 0; index < 2; ++index) {
    assert(thrd_join(threads[index], NULL) == thrd_success);
    assert(decodes[index].status == EMUELLA_J2K_STATUS_OK);
    assert(memcmp(decodes[index].samples,
                  (const uint8_t[]){5, 6, 9, 10}, 4) == 0);
    EmuellaJ2kDecodeWorkV0 work;
    assert(emuella_j2k_image_decode_work(decodes[index].image, &work, NULL) == EMUELLA_J2K_STATUS_OK);
    assert(work.preparation_count == 1 && work.output_allocation_bytes == 4);
    assert(work.code_blocks_decoded == 1);
    emuella_j2k_image_destroy(decodes[index].image);
    emuella_j2k_workspace_destroy(concurrent_workspaces[index]);
  }
  assert(atomic_load(&source_context.overlap_observed));
  assert(atomic_load(&source_context.active_callbacks) == 0);

  emuella_j2k_inspection_destroy(inspection);
  emuella_j2k_decoder_destroy(decoder);
  return 0;
}
