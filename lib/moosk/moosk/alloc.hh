/* moosk buddy allocator — shared between kernel and userspace.
 *
 * Backing memory comes from a registered provider arena (base must be
 * size-aligned, size a power of two):
 *   - kernel: kernel/mm.c serves the arena from the free-page allocator
 *   - userspace: lib/moosk/provider.c registers a static arena
 *     TODO(userspace provider): serve the arena via an mmap-style
 *     syscall once moosk has dynamic memory syscalls.
 */
#ifndef MOOSK_ALLOC_H
#define MOOSK_ALLOC_H

#include <stddef.h>
#include <stdint.h>

#include "moosk/attrs.hh"

// FIXME: Move this into the moosk::alloc namespace!

/* provider hook: returns the backing arena, NULL if none */
struct moosk_arena {
  void *base;
  size_t size; /* pow2, base aligned to size */
};
struct moosk_arena *moosk_arena_provider(void);

/* explicit registration (optional; lazy via provider on first use) */
void moosk_alloc_init(void *base, size_t size);

/* buddy malloc: blocks are pow2 sized; allocations carry a small
 * header. moosk_alloc_aligned additionally guarantees alignment
 * (pow2) by rounding the block order up. */
void *malloc(size_t n) MOOSK_MALLOC;
void free(void *p) MOOSK_TAKES(1);
void *moosk_alloc_aligned(size_t n, size_t align) MOOSK_MALLOC;
/* zeroing malloc: n*m bytes, NULL on overflow or OOM */
void *calloc(size_t n, size_t m) MOOSK_MALLOC;

#endif /* MOOSK_ALLOC_H */
