/* Kernel memory: arena provider for the shared moosk buddy allocator
 * (lib/moosk/alloc.c) + aligned allocation for drivers.
 * TODO(kernel provider): serve the arena from the page/virt-mem layer
 * once it exists; static arena for now. */
#include <stdint.h>

#include "mm.h"
#include "moosk/alloc.h"

#define KPOOL_ORDER 16 /* 64 KiB */

static uint8_t kpool[1u << KPOOL_ORDER]
    __attribute__((aligned(1u << KPOOL_ORDER)));

static struct moosk_arena kernel_arena = {kpool, 1u << KPOOL_ORDER};

struct moosk_arena *moosk_arena_provider(void) { return &kernel_arena; }

void *mm_alloc(size_t size, size_t align) {
  return moosk_alloc_aligned(size, align);
}
