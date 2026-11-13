/* Pow-2 buddy allocator, shared by kernel and userspace.
 * Blocks are power-of-two sized, 32 B .. arena size. Every allocation
 * carries a small header holding the block's order and base (offsets
 * stay recoverable when the user pointer is aligned up). */
#include <stdint.h>

#include "moosk/alloc.hh"
#include "moosk.hh"

#define BUDDY_MIN 5 /* 32 B smallest block (16 B header + payload) */
#define HDR 16
#define ORDER_CAP 32

struct bhdr {
  uint32_t order;
  uint32_t pad;
  uint64_t block; /* arena-relative block base */
};

struct blk {
  struct blk *next;
};

static struct {
  uint8_t *base;
  int max_order;
  struct blk *free[ORDER_CAP + 1];
  int state; /* 0 = fresh, 1 = ready, -1 = no arena */
} buddy;

/* SMP: harts allocate concurrently (the kernel's mm_lock only wraps its
 * own mm_alloc/mm_free wrappers — malloc/calloc/free callers bypass it),
 * so the buddy freelists need their own lock. Uncontended on single
 * cpu / userland. */
static moosk::spinlock buddy_lock;

void moosk_alloc_init(void *base, size_t size) {
  buddy.base = (uint8_t *)base;
  buddy.max_order = 0;
  while ((size_t)1 << buddy.max_order < size)
    buddy.max_order++;
  for (int i = 0; i <= ORDER_CAP; i++)
    buddy.free[i] = 0;
  struct blk *top = (struct blk *)base;
  top->next = 0;
  buddy.free[buddy.max_order] = top;
  buddy.state = 1;
}

static void ensure_init(void) MOOSK_REQUIRES(&buddy_lock) {
  if (buddy.state)
    return;
  struct moosk_arena *a = moosk_arena_provider();
  if (a)
    moosk_alloc_init(a->base, a->size);
  else
    buddy.state = -1;
}

static int order_for(size_t n) {
  int o = BUDDY_MIN;
  while ((size_t)1 << o < n && o < ORDER_CAP)
    o++;
  return o;
}

static void *alloc_order(int o) MOOSK_REQUIRES(&buddy_lock) {
  if (buddy.state != 1 || o > buddy.max_order)
    return 0;

  int k = o;
  while (k <= buddy.max_order && !buddy.free[k])
    k++;
  if (k > buddy.max_order)
    return 0; /* out of memory */

  struct blk *b = buddy.free[k];
  buddy.free[k] = b->next;
  while (k > o) { /* split down to the requested order */
    k--;
    struct blk *half = (struct blk *)((uint8_t *)b + (1u << k));
    half->next = buddy.free[k];
    buddy.free[k] = half;
  }
  return b;
}

/* weak no-op default: userspace has no irq/lock contexts to enforce */
__attribute__((weak)) void moosk_alloc_may_alloc_check(void) {}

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
  (void)caller; /* only used by track_add under MOOSK_DEBUG */
  moosk_alloc_may_alloc_check();
  moosk::guard<moosk::spinlock> g(&buddy_lock);
  ensure_init();
  if (buddy.state != 1)
    return 0;

  if (align <= 16) { /* header keeps small aligns for free */
    int o = order_for(n + HDR);
    struct bhdr *h = (struct bhdr *)alloc_order(o);
    if (!h)
      return 0;
    h->order = (uint32_t)o;
    h->block = (uint64_t)((uint8_t *)h - buddy.base);
    uint8_t *ptr = (uint8_t *)h + HDR;
#if MOOSK_DEBUG
    track_add(ptr, n, caller);
#endif
    return ptr;
  }

  /* big align: reserve slack so the aligned pointer stays in-block */
  int o = order_for(n + HDR + align);
  while ((size_t)1 << o < align)
    o++;
  uint8_t *block = (uint8_t *)alloc_order(o);
  if (!block)
    return 0;
  uint8_t *ptr = (uint8_t *)(((uintptr_t)(block + HDR) + align - 1) &
                             ~(uintptr_t)(align - 1));
  struct bhdr *h = (struct bhdr *)(ptr - HDR);
  h->order = (uint32_t)o;
  h->block = (uint64_t)(block - buddy.base);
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

static void free_impl(void *p) {
  if (!p || buddy.state != 1)
    return;
  moosk_alloc_may_alloc_check();
  moosk::guard<moosk::spinlock> g(&buddy_lock);

#if MOOSK_DEBUG
  track_del(p);
#endif
  struct bhdr *h = (struct bhdr *)((uint8_t *)p - HDR);
  int o = (int)h->order;
  size_t off = (size_t)h->block;

  while (o < buddy.max_order) { /* merge with free buddy */
    size_t buddy_off = off ^ (1u << o);
    struct blk **pp = &buddy.free[o];
    while (*pp && (size_t)((uint8_t *)*pp - buddy.base) != buddy_off)
      pp = &(*pp)->next;
    if (!*pp)
      break;           /* buddy not free */
    *pp = (*pp)->next; /* unlink buddy */
    off &= ~(1u << o); /* merged base = lower buddy */
    o++;
  }
  struct blk *b = (struct blk *)(buddy.base + off);
  b->next = buddy.free[o];
  buddy.free[o] = b;
}

void free(void *p) { free_impl(p); }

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
