/* The threads of C11 that the consumer uses, made of POSIX ones.
 * The sanitisers do not see threads that the C library's own thrd_create
 * starts, and ThreadSanitizer fails in the first function that one calls. */
#ifndef EMUELLA_J2K_SANITISED_THREADS_H
#define EMUELLA_J2K_SANITISED_THREADS_H

#include <pthread.h>
#include <sched.h>
#include <stddef.h>
#include <stdlib.h>

enum { thrd_success, thrd_error };
typedef pthread_t thrd_t;
typedef int (*thrd_start_t)(void *);

typedef struct SanitisedStart {
  thrd_start_t function;
  void *argument;
} SanitisedStart;

static void *sanitised_start(void *opaque) {
  SanitisedStart start = *(SanitisedStart *)opaque;
  free(opaque);
  start.function(start.argument);
  return NULL;
}

static int thrd_create(thrd_t *thread, thrd_start_t function, void *argument) {
  SanitisedStart *start = malloc(sizeof(*start));
  if (start == NULL) {
    return thrd_error;
  }
  start->function = function;
  start->argument = argument;
  if (pthread_create(thread, NULL, sanitised_start, start) != 0) {
    free(start);
    return thrd_error;
  }
  return thrd_success;
}

/* No thread's result is asked for. */
static int thrd_join(thrd_t thread, int *result) {
  if (result != NULL) {
    *result = 0;
  }
  return pthread_join(thread, NULL) == 0 ? thrd_success : thrd_error;
}

static void thrd_yield(void) { sched_yield(); }

#endif
