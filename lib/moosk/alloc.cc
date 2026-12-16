/* Pow-2 buddy allocator, shared by kernel and userspace.
 * Blocks are power-of-two sized, 32 B .. arena size. Every allocation
 * carries a small header holding the block's order and arena (offsets
 * stay recoverable when the user pointer is aligned up). */
#include <stdint.h>

#include "moosk/alloc.hh"
#include "moosk.hh"

#define BUDDY_MIN 5 /* 32 B smallest block (16 B header + payload) */
#define HDR 16
#define ORDER_CAP 32
#define ARENA_CAP 32 /* provider arenas chained before malloc gives up */

struct bhdr {
  uint32_t order;
  uint32_t arena; /* index into buddy.a */
  uint64_t block; /* arena-relative block base */
};

struct blk {
  struct blk *next;
};

/* One provider arena. The freelists are PER ARENA: a block can only ever
 * be linked into the list of the arena it was carved from, so the buddy
 * merge in free_impl can never pair it with a same-offset block of a
 * different arena (a shared freelist would need a range check to tell
 * them apart, and getting that wrong aliases two live blocks). */
struct arena {
  uint8_t *base;
  int max_order;
  struct blk *free[ORDER_CAP + 1];
};

static struct {
  struct arena a[ARENA_CAP];
  unsigned narenas;
} buddy;

/* SMP: harts allocate concurrently (the kernel's mm_lock only wraps its
 * own mm_alloc/mm_free wrappers — malloc/calloc/free callers bypass it),
 * so the buddy freelists need their own lock. Uncontended on single
 * cpu / userland. */
static moosk::spinlock buddy_lock;

/* Register one provider arena. Rejects anything the buddy math cannot
 * address: a non-pow2 size would make the top block larger than the
 * region, so the allocator would hand out memory past its end. */
static int add_arena(void *base, size_t size) MOOSK_REQUIRES(&buddy_lock) {
  if (!base || !size || (size & (size - 1)) || buddy.narenas >= ARENA_CAP)
    return 0;
  int o = 0;
  while (o < ORDER_CAP && (size_t)1 << o < size)
    o++;
  if ((size_t)1 << o < size)
    return 0; /* bigger than the buddy can address */

  struct arena *a = &buddy.a[buddy.narenas];
  a->base = (uint8_t *)base;
  a->max_order = o;
  for (int i = 0; i <= ORDER_CAP; i++)
    a->free[i] = 0;
  struct blk *top = (struct blk *)base;
  top->next = 0;
  a->free[o] = top;
  buddy.narenas++;
  return 1;
}

/* Ask the provider for one more arena able to hold a block of at least
 * min_size bytes (0 = its default). Returns 1 if an arena was added. */
static int grow(size_t min_size) MOOSK_REQUIRES(&buddy_lock) {
  if (buddy.narenas >= ARENA_CAP)
    return 0; /* no room to register it: don't carve a run we'd leak */
  struct moosk_arena a = {};
  if (!moosk_arena_provider(&a, min_size))
    return 0;
  return add_arena(a.base, a.size);
}

void moosk_arena_stats(struct moosk_arena_stats *out) {
  moosk::guard<moosk::spinlock> g(&buddy_lock);
  out->count = buddy.narenas;
  out->total_bytes = 0;
  out->first_base = buddy.narenas ? buddy.a[0].base : 0;
  for (unsigned i = 0; i < buddy.narenas; i++)
    out->total_bytes += (size_t)1 << buddy.a[i].max_order;
}

static int order_for(size_t n) {
  int o = BUDDY_MIN;
  while ((size_t)1 << o < n && o < ORDER_CAP)
    o++;
  return o;
}

/* n + extra, or false if that would wrap. A wrapped size computes a
 * too-small order, so the caller gets a block far smaller than it asked
 * for and its writes run off the end of it. */
static bool size_add(size_t n, size_t extra, size_t *out) {
  if (n > (size_t)-1 - extra)
    return false;
  *out = n + extra;
  return true;
}

/* First arena with a free block of order o, split down to o. Reports the
 * arena index through *arena so the header can record it. */
static void *alloc_order(int o, unsigned *arena) MOOSK_REQUIRES(&buddy_lock) {
  for (unsigned i = 0; i < buddy.narenas; i++) {
    struct arena *a = &buddy.a[i];
    if (o > a->max_order)
      continue;
    int k = o;
    while (k <= a->max_order && !a->free[k])
      k++;
    if (k > a->max_order)
      continue; /* this arena has nothing big enough */

    struct blk *b = a->free[k];
    a->free[k] = b->next;
    while (k > o) { /* split down to the requested order */
      k--;
      struct blk *half = (struct blk *)((uint8_t *)b + ((size_t)1 << k));
      half->next = a->free[k];
      a->free[k] = half;
    }
    *arena = i;
    return b;
  }
  return 0;
}

/* One block of order o, growing the arena set once if the current arenas
 * cannot serve it. A single grow attempt is enough: the provider is asked
 * for an arena that can hold the block, so a second one would not help. */
static void *alloc_block(int o, unsigned *arena) MOOSK_REQUIRES(&buddy_lock) {
  void *b = alloc_order(o, arena);
  if (!b && grow((size_t)1 << o))
    b = alloc_order(o, arena);
  return b;
}

/* weak no-op default: userspace has no irq/lock contexts to enforce */
__attribute__((weak)) void moosk_alloc_may_alloc_check(const void *) {}

/* weak default for the container OOM hook: nothing outside the kernel can
 * report a failed grow, so trap. It lives next to the allocator so the
 * kernel's override (kernel/util.cc) is the only other definition. */
__attribute__((weak, noreturn)) void moosk_oom_violation(unsigned long) {
  __builtin_trap();
}

/* weak defaults for the spinlock tripwire hooks (moosk.hh): a fixed owner
 * token (single-context default) and a trap on violation — the kernel and
 * the host runner override both to panic with a message */
__attribute__((weak)) const void *moosk_spinlock_owner(void) {
  static const char token = 0;
  return &token;
}
__attribute__((weak, noreturn)) void moosk_lock_violation(const char *,
                                                          const void *) {
  __builtin_trap();
}

/* spinlocks are held with irqs off (moosk.hh); outside the kernel there are
 * no irqs to mask, so the save/restore hooks default to no-ops */
__attribute__((weak)) unsigned long moosk_irq_save(void) { return 0; }
__attribute__((weak)) void moosk_irq_restore(unsigned long) {}
/* no arch relax hint outside the kernel (single context or host threads) */
__attribute__((weak)) void moosk_cpu_relax(void) {}

#if MOOSK_DEBUG
/* Live-allocation registry for leak detection: open-addressing hash of
 * ptr -> {requested size, caller}. Updated under buddy_lock (the impl
 * fns below pass the real caller down, so wrappers stay thin). */
#define HEAP_TRACK_CAP 4096 /* pow2 */
#define HEAP_TOMBSTONE ((void *)(uintptr_t)1)
struct heap_ent {
  void *ptr; /* NULL = empty, HEAP_TOMBSTONE = deleted */
  size_t size;
  void *caller;
};
static struct heap_ent heap_tab[HEAP_TRACK_CAP] MOOSK_GUARDED_BY(buddy_lock);
static size_t heap_out_bytes MOOSK_GUARDED_BY(buddy_lock);
static size_t heap_out_count MOOSK_GUARDED_BY(buddy_lock);
static uint64_t heap_allocs MOOSK_GUARDED_BY(buddy_lock);
static uint64_t heap_frees MOOSK_GUARDED_BY(buddy_lock);

static void track_add(void *p, size_t n, void *caller)
    MOOSK_REQUIRES(&buddy_lock) {
  unsigned i = (unsigned)(((uintptr_t)p >> 4) & (HEAP_TRACK_CAP - 1));
  unsigned tomb = HEAP_TRACK_CAP;
  for (unsigned k = 0; k < HEAP_TRACK_CAP; k++) {
    unsigned j = (i + k) & (HEAP_TRACK_CAP - 1);
    if (heap_tab[j].ptr == p)
      return; /* duplicate alloc of same ptr: allocator bug, don't count */
    if (heap_tab[j].ptr == HEAP_TOMBSTONE && tomb == HEAP_TRACK_CAP)
      tomb = j;
    if (heap_tab[j].ptr == NULL) {
      if (tomb == HEAP_TRACK_CAP)
        tomb = j;
      heap_tab[tomb].ptr = p;
      heap_tab[tomb].size = n;
      heap_tab[tomb].caller = caller;
      heap_out_bytes += n;
      heap_out_count++;
      heap_allocs++;
      return;
    }
  }
  /* table full: count the stats, drop the entry */
  heap_out_bytes += n;
  heap_out_count++;
  heap_allocs++;
}

static void track_del(void *p) MOOSK_REQUIRES(&buddy_lock) {
  unsigned i = (unsigned)(((uintptr_t)p >> 4) & (HEAP_TRACK_CAP - 1));
  for (unsigned k = 0; k < HEAP_TRACK_CAP; k++) {
    unsigned j = (i + k) & (HEAP_TRACK_CAP - 1);
    if (heap_tab[j].ptr == p) {
      heap_out_bytes -= heap_tab[j].size;
      heap_out_count--;
      heap_frees++;
      heap_tab[j].ptr = HEAP_TOMBSTONE;
      return;
    }
    if (heap_tab[j].ptr == NULL)
      return; /* not tracked (table full at insert) */
  }
}

void moosk_heap_stats(struct moosk_heap_stats *out) {
  moosk::guard<moosk::spinlock> g(&buddy_lock);
  out->outstanding_bytes = heap_out_bytes;
  out->outstanding_count = heap_out_count;
  out->total_allocs = heap_allocs;
  out->total_frees = heap_frees;
}

unsigned moosk_heap_top(void **callers, size_t *bytes, unsigned *counts,
                        unsigned cap) {
  /* static aggregation buffers: too big for a kernel task stack */
  static void *cs[HEAP_TRACK_CAP];
  static size_t bs[HEAP_TRACK_CAP];
  static unsigned ct[HEAP_TRACK_CAP];
  unsigned m = 0;
  moosk::guard<moosk::spinlock> g(&buddy_lock);
  for (unsigned j = 0; j < HEAP_TRACK_CAP; j++) {
    if (!heap_tab[j].ptr || heap_tab[j].ptr == HEAP_TOMBSTONE)
      continue;
    unsigned m2 = 0;
    while (m2 < m && cs[m2] != heap_tab[j].caller)
      m2++;
    if (m2 == m && m < HEAP_TRACK_CAP) {
      cs[m] = heap_tab[j].caller;
      bs[m] = 0;
      ct[m] = 0;
      m++;
    }
    if (m2 < m) {
      bs[m2] += heap_tab[j].size;
      ct[m2]++;
    }
  }
  /* selection of the top `cap` sites by outstanding bytes */
  unsigned n = m < cap ? m : cap;
  for (unsigned i = 0; i < n; i++) {
    unsigned best = i;
    for (unsigned j = i + 1; j < m; j++)
      if (bs[j] > bs[best])
        best = j;
    void *tc = cs[i];
    size_t tb = bs[i];
    unsigned tct = ct[i];
    cs[i] = cs[best];
    bs[i] = bs[best];
    ct[i] = ct[best];
    cs[best] = tc;
    bs[best] = tb;
    ct[best] = tct;
    callers[i] = cs[i];
    bytes[i] = bs[i];
    counts[i] = ct[i];
  }
  return n;
}
#endif /* MOOSK_DEBUG */

static void *alloc_aligned_impl(size_t n, size_t align, void *caller) {
  moosk_alloc_may_alloc_check(caller);
  moosk::guard<moosk::spinlock> g(&buddy_lock);

  unsigned ai = 0;
  if (align <= 16) { /* header keeps small aligns for free */
    size_t need;
    if (!size_add(n, HDR, &need))
      return 0;
    int o = order_for(need);
    struct bhdr *h = (struct bhdr *)alloc_block(o, &ai);
    if (!h)
      return 0;
    h->order = (uint32_t)o;
    h->arena = ai;
    h->block = (uint64_t)((uint8_t *)h - buddy.a[ai].base);
    uint8_t *ptr = (uint8_t *)h + HDR;
#if MOOSK_DEBUG
    track_add(ptr, n, caller);
#endif
    return ptr;
  }

  /* big align: reserve slack so the aligned pointer stays in-block */
  size_t need;
  if (!size_add(n, HDR, &need) || !size_add(need, align, &need))
    return 0;
  int o = order_for(need);
  while ((size_t)1 << o < align)
    o++;
  uint8_t *block = (uint8_t *)alloc_block(o, &ai);
  if (!block)
    return 0;
  uint8_t *ptr = (uint8_t *)(((uintptr_t)(block + HDR) + align - 1) &
                             ~(uintptr_t)(align - 1));
  struct bhdr *h = (struct bhdr *)(ptr - HDR);
  h->order = (uint32_t)o;
  h->arena = ai;
  h->block = (uint64_t)(block - buddy.a[ai].base);
#if MOOSK_DEBUG
  track_add(ptr, n, caller);
#endif
  return ptr;
}

void *moosk_alloc_aligned(size_t n, size_t align) {
  return alloc_aligned_impl(n, align, __builtin_return_address(0));
}

void *malloc(size_t n) {
  if (!n)
    return NULL; /* C11: malloc(0) may return NULL */
  return alloc_aligned_impl(n, 1, __builtin_return_address(0));
}

static void free_impl(void *p, void *caller) {
  if (!p)
    return;
  moosk_alloc_may_alloc_check(caller);
  moosk::guard<moosk::spinlock> g(&buddy_lock);
  if (!buddy.narenas)
    return;

#if MOOSK_DEBUG
  track_del(p);
#endif
  struct bhdr *h = (struct bhdr *)((uint8_t *)p - HDR);
  int o = (int)h->order;
  struct arena *a = &buddy.a[h->arena];
  size_t off = (size_t)h->block;

  while (o < a->max_order) { /* merge with free buddy */
    size_t buddy_off = off ^ ((size_t)1 << o);
    struct blk **pp = &a->free[o];
    while (*pp && (size_t)((uint8_t *)*pp - a->base) != buddy_off)
      pp = &(*pp)->next;
    if (!*pp)
      break;                  /* buddy not free */
    *pp = (*pp)->next;        /* unlink buddy */
    off &= ~((size_t)1 << o); /* merged base = lower buddy */
    o++;
  }
  struct blk *b = (struct blk *)(a->base + off);
  b->next = a->free[o];
  a->free[o] = b;
}

void free(void *p) { free_impl(p, __builtin_return_address(0)); }

void *calloc(size_t n, size_t m) {
  if (m && n > (size_t)-1 / m)
    return 0;
  size_t tot = n * m;
  if (!tot)
    return NULL;
  uint8_t *p =
      (uint8_t *)alloc_aligned_impl(tot, 1, __builtin_return_address(0));
  if (p)
    for (size_t i = 0; i < tot; i++)
      p[i] = 0;
  return p;
}
