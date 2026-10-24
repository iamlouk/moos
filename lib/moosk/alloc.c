/* Pow-2 buddy allocator over a static pool.
 * Blocks are power-of-two sized, 16 B .. 64 KiB; the order of each
 * allocation is tracked in a per-min-block map for O(1) free(). */
#include <stdint.h>

#include "moosk.h"

#define POOL_MAX 16 /* top order: 64 KiB block */
#define POOL_MIN 4  /* min order: 16 B block */
#define POOL_SIZE (1u << POOL_MAX)

struct blk {
  struct blk *next;
};

static uint8_t pool[POOL_SIZE] __attribute__((aligned(64)));
static struct blk *freelist[POOL_MAX + 1];
/* order of the allocation covering each min-sized slot */
static uint8_t bmap[1u << (POOL_MAX - POOL_MIN)];
static int inited;

static void buddy_init(void) {
  struct blk *top = (struct blk *)pool;
  top->next = 0;
  freelist[POOL_MAX] = top;
  inited = 1;
}

static int order_for(size_t n) {
  int o = POOL_MIN;
  while ((size_t)1 << o < n && o < POOL_MAX)
    o++;
  return o;
}

void *malloc(size_t n) {
  if (!inited)
    buddy_init();

  int o = order_for(n);
  int k = o;
  while (k <= POOL_MAX && !freelist[k])
    k++;
  if (k > POOL_MAX)
    return 0; /* out of memory */

  struct blk *b = freelist[k];
  freelist[k] = b->next;
  while (k > o) { /* split down to the requested order */
    k--;
    struct blk *half = (struct blk *)((uint8_t *)b + (1u << k));
    half->next = freelist[k];
    freelist[k] = half;
  }
  bmap[((uint8_t *)b - pool) >> POOL_MIN] = (uint8_t)o;
  return b;
}

void free(void *p) {
  if (!p || !inited)
    return;

  size_t off = (uint8_t *)p - pool;
  int o = bmap[off >> POOL_MIN];
  bmap[off >> POOL_MIN] = 0;

  while (o < POOL_MAX) { /* merge with free buddy */
    size_t buddy_off = off ^ (1u << o);
    struct blk **pp = &freelist[o];
    while (*pp && (size_t)((uint8_t *)*pp - pool) != buddy_off)
      pp = &(*pp)->next;
    if (!*pp)
      break; /* buddy not free */
    *pp = (*pp)->next; /* unlink buddy */
    off &= ~(1u << o); /* merged base = lower buddy */
    o++;
  }
  struct blk *b = (struct blk *)(pool + off);
  b->next = freelist[o];
  freelist[o] = b;
}
