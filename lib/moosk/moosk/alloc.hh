/* moosk buddy allocator — shared between kernel and userspace.
 *
 * Backing memory comes from a provider hook that hands out arenas on
 * demand, so the heap grows with the workload instead of hitting a fixed
 * ceiling:
 *   - kernel: kernel/mm.cc serves arenas from the free-page allocator
 *   - userspace: lib/moosk/provider.cc serves them via an mmap syscall
 */
#ifndef MOOSK_ALLOC_H
#define MOOSK_ALLOC_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "moosk/attrs.hh"

#ifndef MOOSK_DEBUG
#define MOOSK_DEBUG 0
#endif

// FIXME: move into the moosk::alloc namespace; blocked on the global
// C-linkage malloc/free/calloc names that kernel and user code call

/* One backing arena: `size` bytes (a power of two) starting at `base`.
 * The allocator never gives an arena back, so a provider must return a
 * region disjoint from every region it returned before — handing out the
 * same pages twice would alias blocks that are still live. */
struct moosk_arena {
  void *base;
  size_t size; /* pow2 */
};

/* Provider hook: fill *out with a fresh arena of at least `min_size`
 * bytes (0 = the provider's own default) and return true, or return
 * false when no more memory is available. Called on first use and again
 * whenever the allocator cannot serve a request, so a single large
 * allocation can carve a correspondingly large arena. Called with the
 * buddy lock held: it must not allocate from this allocator. */
bool moosk_arena_provider(struct moosk_arena *out, size_t min_size);

/* explicit registration (optional; lazy via provider on first use) */
void moosk_alloc_init(void *base, size_t size);

/* arenas currently backing the allocator, for introspection */
struct moosk_arena_stats {
  size_t total_bytes; /* sum over all arenas */
  unsigned count;
  void *first_base; /* base of the first arena, NULL if none */
};
void moosk_arena_stats(struct moosk_arena_stats *out);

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
