/* userspace arena provider for the moosk buddy allocator.
 * TODO(userspace provider): obtain the arena via an mmap-style syscall
 * once moosk has dynamic memory syscalls; static pool for now. */
#include <stdint.h>

#include "moosk/alloc.h"

#define UPOOL_ORDER 16 /* 64 KiB */

static uint8_t upool[1u << UPOOL_ORDER]
    __attribute__((aligned(1u << UPOOL_ORDER)));

static struct moosk_arena user_arena = {upool, 1u << UPOOL_ORDER};

struct moosk_arena *moosk_arena_provider(void) { return &user_arena; }
