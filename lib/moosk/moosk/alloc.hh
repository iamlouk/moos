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

#ifndef MOOSK_DEBUG
#define MOOSK_DEBUG 0
#endif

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

/* alloc-context guard hook, called on EVERY malloc/calloc/free entry.
 * Weak no-op default (userspace). The kernel overrides it with a strong
 * definition that panics on forbidden contexts — allocation inside an
 * irq (self-deadlock on the buddy lock against the interrupted task) or
 * under the scheduler lock (lock-order inversion against task-context
 * allocators: the -smp 2/4 wedge). Kernel-side rules enforced elsewhere:
 * alloc/free BEFORE taking sched_lock, never inside. */
void moosk_alloc_may_alloc_check(void);

#if MOOSK_DEBUG
/* Debug heap-leak tracking: registry of live allocations at the malloc
 * choke point (alloc.cc), updated under the buddy lock. Compare
 * outstanding counts across a workload instead of expecting zero — the
 * kernel intentionally retains some allocations (9p rpc, console). */
struct moosk_heap_stats {
  size_t outstanding_bytes; /* requested bytes currently allocated */
  size_t outstanding_count;
  uint64_t total_allocs, total_frees;
};
void moosk_heap_stats(struct moosk_heap_stats *out);
/* top callsites by outstanding bytes: fills parallel arrays (caller
 * address, bytes, alloc count), returns the number written (<= cap) */
unsigned moosk_heap_top(void **callers, size_t *bytes, unsigned *counts,
                        unsigned cap);
#endif

#endif /* MOOSK_ALLOC_H */
