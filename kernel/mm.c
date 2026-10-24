/* Kernel memory: free-page allocator over RAM above the kernel image.
 * Serves as arena provider for the shared moosk buddy allocator
 * (lib/moosk/alloc.c) and hands out pages for page tables etc. */
#include <stdint.h>

#include "mm.h"
#include "moosk/alloc.h"
#include "printk.h"
#include "shell.h"

#define PAGE 4096UL
#define ARENA_PAGES (1024UL) /* 4 MiB buddy arena */

extern char __stack_top[]; /* end of the kernel image (linker.ld) */

struct pg {
  struct pg *next;
};

static struct pg *freelist;
static unsigned long npages_free;

/* ranges the allocator must not hand out (dtb blob, later reserved mem) */
static struct {
  uintptr_t start, end;
} reserved[4];
static unsigned nreserved;

static struct moosk_arena arena; /* lazily carved from the free pages */

void mm_add_reserved(uintptr_t start, size_t len) {
  if (nreserved < 4 && len) {
    reserved[nreserved].start = start & ~(PAGE - 1);
    reserved[nreserved].end = (start + len + PAGE - 1) & ~(PAGE - 1);
    nreserved++;
  }
}

static int is_reserved(uintptr_t p) {
  for (unsigned i = 0; i < nreserved; i++)
    if (p >= reserved[i].start && p + PAGE <= reserved[i].end)
      return 1;
  return 0;
}

void mm_page_init(uintptr_t ram_base, size_t ram_size) {
  uintptr_t start = ((uintptr_t)__stack_top + PAGE - 1) & ~(PAGE - 1);
  uintptr_t end = ram_base + ram_size;
  struct pg *tail = NULL; /* keep the list in ascending address order */
  for (uintptr_t p = start; p + PAGE <= end; p += PAGE) {
    if (is_reserved(p))
      continue;
    struct pg *pg = (struct pg *)p;
    pg->next = NULL;
    if (tail)
      tail->next = pg;
    else
      freelist = pg;
    tail = pg;
    npages_free++;
  }
}

void *mm_page_alloc(void) { return mm_pages_alloc_contig(1); }

/* the free list is built ascending; runs only match if they also appear
 * in list order (freed pages land at the head, so search is conservative) */
void *mm_pages_alloc_contig(size_t n) {
  if (!n)
    return NULL;
  struct pg **run_start = &freelist;
  struct pg *first = NULL;
  size_t run = 0;
  for (struct pg **pp = &freelist; *pp; pp = &(*pp)->next) {
    struct pg *cur = *pp;
    if (!first || (uintptr_t)cur != (uintptr_t)first + run * PAGE) {
      first = cur;
      run_start = pp;
      run = 0;
    }
    run++;
    if (run == n) { /* splice the run out of the list */
      *run_start = cur->next;
      npages_free -= n;
      return first;
    }
  }
  return NULL;
}

void mm_page_free(void *page) {
  if (!page)
    return;
  struct pg *pg = page;
  pg->next = freelist;
  freelist = pg;
  npages_free++;
}

unsigned long mm_free_pages(void) { return npages_free; }

/* buddy arena backing: one contiguous run, grabbed on first malloc.
 * TODO: refill/chain arenas when the kernel grows; 4 MiB for now. */
struct moosk_arena *moosk_arena_provider(void) {
  if (!arena.base) {
    arena.base = mm_pages_alloc_contig(ARENA_PAGES);
    if (arena.base)
      arena.size = ARENA_PAGES * PAGE;
  }
  return arena.base ? &arena : NULL;
}

void *mm_alloc(size_t size, size_t align) {
  return moosk_alloc_aligned(size, align);
}

static int cmd_mem(int argc, char **argv) {
  (void)argc;
  (void)argv;
  struct moosk_arena *a = moosk_arena_provider(); /* touch: arena exists */
  if (a)
    printk("moosk: arena %lu KiB @ 0x%lx\n", (unsigned long)a->size >> 10,
           (unsigned long)a->base);
  else
    printk("moosk: arena none\n");
  printk("moosk: free pages %lu (%lu MiB)\n", npages_free,
         npages_free * PAGE >> 20);
  return 0;
}
SHELL_CMD("mem", "memory stats", cmd_mem);
