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

static void ensure_init(void) {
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

static void *alloc_order(int o) {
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

/* SMP: harts allocate concurrently (the kernel's mm_lock only wraps its
 * own mm_alloc/mm_free wrappers — malloc/calloc/free callers bypass it),
 * so the buddy freelists need their own lock. Uncontended on single
 * cpu / userland. */
static moosk::spinlock buddy_lock;

/* weak no-op default: userspace has no irq/lock contexts to enforce */
__attribute__((weak)) void moosk_alloc_may_alloc_check(void) {}

void *moosk_alloc_aligned(size_t n, size_t align) {
  moosk_alloc_may_alloc_check();
  moosk::guard<moosk::spinlock> g(buddy_lock);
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
    return (uint8_t *)h + HDR;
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
  return ptr;
}

void *malloc(size_t n) {
  if (!n)
    return NULL; /* C11: malloc(0) may return NULL */
  return moosk_alloc_aligned(n, 1);
}

void free(void *p) {
  if (!p || buddy.state != 1)
    return;
  moosk_alloc_may_alloc_check();
  moosk::guard<moosk::spinlock> g(buddy_lock);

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

void *calloc(size_t n, size_t m) {
  if (m && n > (size_t)-1 / m)
    return 0;
  size_t tot = n * m;
  if (!tot)
    return NULL;
  uint8_t *p = (uint8_t *)malloc(tot);
  if (p)
    for (size_t i = 0; i < tot; i++)
      p[i] = 0;
  return p;
}
