/* userspace arena provider for the moosk buddy allocator: one anonymous
 * mmap region per call (kernel picks the address; a pow2 length lands
 * pow2-aligned so the buddy allocator can use it directly). */
#include <stdint.h>

#include "moosk/alloc.hh"
#include "moosk/syscall.hh"

#define UARENA_ORDER 20 /* 1 MiB */

static void *map_arena(size_t len) {
  long r = (long)moosk_mmap(NULL, len, MOOSK_PROT_READ | MOOSK_PROT_WRITE,
                            MOOSK_MAP_ANON);
  return r > 0 ? (void *)r : NULL;
}

bool moosk_arena_provider(struct moosk_arena *out, size_t min_size) {
  size_t len = (size_t)1 << UARENA_ORDER;
  if (min_size > len)
    len = min_size; /* pow2: the allocator asks for 1 << order */
  void *base = map_arena(len);
  if (!base && len > ((size_t)1 << UARENA_ORDER)) {
    /* the request needs more than the address space has left: fall back
     * to the default so the arena set still grows for smaller blocks */
    len = (size_t)1 << UARENA_ORDER;
    base = map_arena(len);
  }
  if (!base)
    return false;
  out->base = base;
  out->size = len;
  return true;
}
