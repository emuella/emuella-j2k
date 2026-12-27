/* The general decoder keeps a positioned source. Hold its first read until
 * the other call enters the callback, as for the indexed decoder. A container
 * decoder may hold the entire file, so synchronise the two callers instead. */
#ifdef NDEBUG
#error "The native C ABI consumers require assertions"
#endif

#ifdef __cplusplus
typedef std::atomic<int> ReadyCount;
#else
typedef atomic_int ReadyCount;
#endif

struct SharedRequest {
  ReadyCount *ready;
  const EmuellaJ2kGeneralDecoder *general;
  const EmuellaJ2kContainerDecoder *container;
  const char *directory;
  unsigned index;
};

static int shared_request(void *opaque) {
  const struct SharedRequest *call = (const struct SharedRequest *)opaque;
#ifdef __cplusplus
  call->ready->fetch_add(1);
  while (call->ready->load() < 2)
    std::this_thread::yield();
#else
  atomic_fetch_add(call->ready, 1);
  while (atomic_load(call->ready) < 2)
    thrd_yield();
#endif
  if (call->container != NULL) {
    test_container_case(call->container, call->directory, "container-sycc", call->index ? 7 : 5);
    return 0;
  }

  EmuellaJ2kGeneralDecodeRequestV0 request = general_request(&GENERAL_CASES[0]);
  request.window = EMUELLA_J2K_WINDOW_REGION;
  request.x = request.y = call->index;
  request.width = request.height = 2;
  EmuellaJ2kImage *image = NULL;
  if (call->index == 0) {
    assert(emuella_j2k_general_decode(call->general, &request, &image, NULL) == EMUELLA_J2K_STATUS_OK);
  } else {
    EmuellaJ2kGeneralDecodeWorkV0 work;
    assert(emuella_j2k_general_decode_with_work(call->general, &request, NULL, &image, &work, NULL) ==
           EMUELLA_J2K_STATUS_OK);
    assert(work.code_blocks_decoded == 1);
  }
  uint8_t samples[4];
  const uint8_t expected[2][4] = {{0, 1, 4, 5}, {5, 6, 9, 10}};
  assert(emuella_j2k_image_copy_component(image, 0, samples, sizeof(samples), 2, NULL) ==
         EMUELLA_J2K_STATUS_OK);
  assert(memcmp(samples, expected[call->index], sizeof(samples)) == 0);
  emuella_j2k_image_destroy(image);
  return 0;
}

static void shared_pair(const EmuellaJ2kGeneralDecoder *general,
                        const EmuellaJ2kContainerDecoder *container, const char *directory) {
  ReadyCount ready;
  struct SharedRequest requests[] = {
      {&ready, general, container, directory, 0},
      {&ready, general, container, directory, 1},
  };
#ifdef __cplusplus
  ready.store(0);
  std::thread first(shared_request, &requests[0]);
  std::thread second(shared_request, &requests[1]);
  first.join();
  second.join();
#else
  atomic_init(&ready, 0);
  thrd_t threads[2];
  for (unsigned i = 0; i < 2; ++i)
    assert(thrd_create(&threads[i], shared_request, &requests[i]) == thrd_success);
  for (unsigned i = 0; i < 2; ++i)
    assert(thrd_join(threads[i], NULL) == thrd_success);
#endif
}

static void test_shared_decoders(const char *directory) {
#ifdef __cplusplus
  SourceContext context{CODESTREAM, sizeof(CODESTREAM)};
#else
  SourceContext context;
  context.bytes = CODESTREAM;
  context.length = sizeof(CODESTREAM);
  atomic_init(&context.concurrent_mode, false);
  atomic_init(&context.barrier_entries, 0);
  atomic_init(&context.active_callbacks, 0);
  atomic_init(&context.overlap_observed, false);
#endif
  EmuellaJ2kSourceV0 source = {
      sizeof(source), EMUELLA_J2K_ABI_VERSION, 0, sizeof(CODESTREAM), &context, read_at};
  EmuellaJ2kGeneralDecoder *general = NULL;
  assert(emuella_j2k_general_decoder_create(&source, NULL, &general, NULL) == EMUELLA_J2K_STATUS_OK);
  atomic_store(&context.concurrent_mode, true);
  shared_pair(general, NULL, directory);
  assert(atomic_load(&context.overlap_observed) && atomic_load(&context.active_callbacks) == 0);
  emuella_j2k_general_decoder_destroy(general);

  size_t length = 0;
  uint8_t *bytes = general_read_file(directory, "container-sycc.jp2", &length);
  struct MultiSourceContext file = {bytes, length};
  EmuellaJ2kSourceV0 container_source = {
      sizeof(container_source), EMUELLA_J2K_ABI_VERSION, 0, (uint64_t)length, &file, multi_read_at};
  EmuellaJ2kContainerDecoder *container = NULL;
  assert(emuella_j2k_container_decoder_create(&container_source, NULL, &container, NULL) ==
         EMUELLA_J2K_STATUS_OK);
  shared_pair(NULL, container, directory);
  emuella_j2k_container_decoder_destroy(container);
  assert(emuella_j2k_container_decoder_create_positioned(&container_source, NULL, NULL, &container, NULL) ==
         EMUELLA_J2K_STATUS_OK);
  shared_pair(NULL, container, directory);
  emuella_j2k_container_decoder_destroy(container);
  free(bytes);
}
