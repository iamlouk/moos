#include <stdint.h>

#include "mm.h"

#define POOL_SIZE (64 * 1024)

static uint8_t pool[POOL_SIZE] __attribute__((aligned(4096)));
static size_t used;

void *mm_alloc(size_t size, size_t align) {
  uintptr_t base = (uintptr_t)pool;
  uintptr_t p = (base + used + align - 1) & ~(uintptr_t)(align - 1);
  if (size > POOL_SIZE || p - base + size > POOL_SIZE)
    return NULL;
  used = (size_t)(p - base) + size;
  return (void *)p;
}

void mm_reset(void) { used = 0; }
