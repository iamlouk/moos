/* userspace arena provider for the moosk buddy allocator: one
 * anonymous mmap region (kernel picks the address; pow2 sizes land
 * pow2-aligned so the buddy allocator can use it directly). */
#include <stdint.h>

#include "moosk/alloc.h"
#include "moosk/syscall.h"

#define UARENA_ORDER 20 /* 1 MiB */

static struct moosk_arena user_arena;

struct moosk_arena *moosk_arena_provider(void) {
  if (!user_arena.base) {
    long r = (long)moosk_mmap(NULL, (size_t)1 << UARENA_ORDER,
                              MOOSK_PROT_READ | MOOSK_PROT_WRITE,
                              MOOSK_MAP_ANON);
    if (r > 0) {
      user_arena.base = (void *)r;
      user_arena.size = (size_t)1 << UARENA_ORDER;
    }
  }
  return user_arena.base ? &user_arena : NULL;
}
