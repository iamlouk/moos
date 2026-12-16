/* Kernel memory: free-page allocator over RAM above the kernel image.
 * Serves as arena provider for the shared moosk buddy allocator
 * (lib/moosk/alloc.cc) and hands out pages for page tables etc. */
#include <stdint.h>

#include "config.hh"
#include "hal.hh"
#include "mm.hh"
#include "moosk/alloc.hh"
#include "moosk/string.hh"
#include "printk.hh"
#include "shell.hh"
#include "util.hh"

namespace moos {
#define PAGE hal::page_size
/* default buddy arena: 4 MiB, the smallest run worth carving */
#define ARENA_PAGES ((unsigned long)cfg::mm_arena_pages)

/* linker-provided symbol
 * NOLINTNEXTLINE(bugprone-reserved-identifier) */
extern "C" char __stack_top[]; /* end of the kernel image (linker.ld) */

struct pg {
  struct pg *next;
};

/* page allocator lock: its callers hold DIFFERENT locks (buddy_lock for
 * the arena refill, the BKL for syscall page tables), so they can race
 * each other — the freelist needs its own atomic lock */
static moosk::spinlock page_lock;
static struct pg *freelist MOOSK_GUARDED_BY(page_lock);
static unsigned long npages_free MOOSK_GUARDED_BY(page_lock);

/* ranges the allocator must not hand out (dtb blob, later reserved mem) */
#define MM_MAX_RESERVED cfg::mm_max_reserved
static struct {
  uintptr_t start, end;
} reserved[MM_MAX_RESERVED];
static unsigned nreserved;

void mm_add_reserved(uintptr_t start, size_t len) {
  /* TRIPWIRE (permanent): silently dropping a reservation would hand
   * out memory that must stay reserved (e.g. the dtb blob) */
  if (!len)
    return;
  if (nreserved >= MM_MAX_RESERVED)
    panic("mm: reserved table full (%d ranges)\n", MM_MAX_RESERVED);
  reserved[nreserved].start = start & ~(PAGE - 1);
  reserved[nreserved].end = (start + len + PAGE - 1) & ~(PAGE - 1);
  nreserved++;
}

static int is_reserved(uintptr_t p) {
  for (unsigned i = 0; i < nreserved; i++)
    if (p >= reserved[i].start && p + PAGE <= reserved[i].end)
      return 1;
  return 0;
}

/* boot-time free-list build, pre-scheduler: single-threaded, page_lock
 * not needed yet */
void mm_page_init(uintptr_t ram_base, size_t ram_size) MOOSK_NO_TSA {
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
  moosk::guard<moosk::spinlock> g(&page_lock);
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
  moosk::guard<moosk::spinlock> g(&page_lock);
  struct pg *pg = (struct pg *)page;
  pg->next = freelist;
  freelist = pg;
  npages_free++;
}

unsigned long mm_free_pages(void) {
  moosk::guard<moosk::spinlock> g(&page_lock);
  return npages_free;
}

/* malloc lock: tasks AND secondary cpus allocate concurrently (9p,
 * loader, syscalls). Pure atomic spinlock, NO sleeping: callers may
 * hold sched_lock (task_create), and sleeping here would both deadlock
 * against sched_wake_all's sched_lock and break secondaries whose
 * current is still NULL. Sections are short (buddy alloc/free). */
static moosk::spinlock mm_lock_lk;

/* buddy arena backing: one run of pages per call, carved from the page
 * allocator. The buddy allocator asks again whenever its arenas cannot
 * serve a request, so the heap grows with demand instead of hitting a
 * fixed ceiling; `min_size` lets a single large allocation carve a run
 * big enough to hold it. Runs are never handed back: the buddy allocator
 * has no "arena is empty" signal, and a recycled run could be given to a
 * second arena while blocks of the first still point into it.
 * Global scope: declared (C linkage) in moosk/alloc.h. */
static bool moosk_arena_provider_impl(struct moosk_arena *out,
                                      size_t min_size) {
  /* NO irq masking here: callers hold buddy_lock (possibly with irqs
   * off) and an unconditional re-enable here broke that state — a tick
   * could then preempt mid-task_new and observe half-built tasks. The
   * page allocator takes its own lock, so plain atomics suffice. */
  size_t npages = ARENA_PAGES;
  if (min_size > ARENA_PAGES * PAGE)
    npages = (min_size + PAGE - 1) >> hal::page_shift;
  void *p = mm_pages_alloc_contig(npages);
  if (!p && npages > ARENA_PAGES) {
    /* the request needs a bigger run than the page allocator can still
     * find: fall back to the default so the arena set grows anyway */
    npages = ARENA_PAGES;
    p = mm_pages_alloc_contig(npages);
  }
  if (!p)
    return false;
  out->base = p;
  out->size = npages * PAGE;
  return true;
}

void *mm_alloc(size_t size, size_t align) {
  moosk::guard<moosk::spinlock> g(&mm_lock_lk);
  return moosk_alloc_aligned(size, align);
}

void mm_free(void *p) {
  if (!p)
    return;
  moosk::guard<moosk::spinlock> g(&mm_lock_lk);
  free(p);
}

SHELL_CMD("mem", "memory stats",
          [](struct console *con, int, const moosk::strref *) {
            struct moosk_arena_stats st;
            moosk_arena_stats(&st);
            if (st.count)
              sh_printf(con, "moosk: arena %u run(s), %lu KiB total @ 0x%lx\n",
                        st.count, (unsigned long)st.total_bytes >> 10,
                        (unsigned long)st.first_base);
            else
              sh_printf(con, "moosk: arena none\n");
            unsigned long free_pages = mm_free_pages();
            sh_printf(con, "moosk: free pages %lu (%lu MiB)\n", free_pages,
                      free_pages * PAGE >> hal::mib_shift);
            return 0;
          });

#if MOOSK_DEBUG
#define HEAP_TOP_MAX cfg::mm_heap_top_max
SHELL_CMD("heap", "heap allocation stats (debug builds)",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (argc >= 2 && argv[1] == "top") {
              unsigned cap = HEAP_TOP_MAX;
              if (argc >= 3) {
                uint32_t n;
                if (u32_parse(argv[2], &n) || !n || n > HEAP_TOP_MAX)
                  n = HEAP_TOP_MAX;
                cap = n;
              }
              void *callers[HEAP_TOP_MAX];
              size_t bytes[HEAP_TOP_MAX];
              unsigned counts[HEAP_TOP_MAX];
              unsigned n = moosk_heap_top(callers, bytes, counts, cap);
              sh_printf(con, "moosk: heap top %u sites (outstanding):\n", n);
              for (unsigned i = 0; i < n; i++)
                sh_printf(con, "moosk:   %p  %lu B  %u allocs\n", callers[i],
                          (unsigned long)bytes[i], counts[i]);
              return 0;
            }
            struct moosk_heap_stats st;
            moosk_heap_stats(&st);
            sh_printf(con,
                      "moosk: heap outstanding %lu allocs, %lu bytes "
                      "(total %llu allocs / %llu frees)\n",
                      (unsigned long)st.outstanding_count,
                      (unsigned long)st.outstanding_bytes,
                      (unsigned long long)st.total_allocs,
                      (unsigned long long)st.total_frees);
            return 0;
          });
#endif

/* The MMU user-page backend: a page from the allocator, mapped at the user
 * VA with the page tables. The loader writes its content through the
 * physical page, so the final permissions can be set right at map time. */
static uintptr_t mmu_reserve_base(void *) { return 0; }

static int mmu_user_map(void *as, uintptr_t va, unsigned prot, void **kpage) {
  void *p = mm_page_alloc();
  if (!p)
    return MOOSK_ENOMEM;
  memset(p, 0, hal::page_size);
  int rc = hal::aspace_map(as, va, (uintptr_t)p, prot);
  if (rc) {
    mm_page_free(p);
    return rc;
  }
  *kpage = p;
  return 0;
}

static int mmu_user_protect(void *, uintptr_t, unsigned) { return 0; }

static void mmu_user_unmap(void *as, uintptr_t va) {
  uintptr_t pa;
  if (!hal::aspace_unmap(as, va, &pa))
    mm_page_free((void *)pa);
}

/* aspace_destroy already frees the pages reachable from the tables */
static void mmu_user_release(void *) {}

static const struct hal::user_page_ops mmu_user_pages = {
    .reserve_base = mmu_reserve_base,
    .map = mmu_user_map,
    .protect = mmu_user_protect,
    .unmap = mmu_user_unmap,
    .release = mmu_user_release,
};

const struct hal::user_page_ops *hal::user_pages = &mmu_user_pages;

void hal::user_pages_install(const struct hal::user_page_ops *ops) {
  if (!ops || !ops->map || !ops->protect || !ops->unmap || !ops->release ||
      !ops->reserve_base)
    panic("hal: incomplete user_page_ops\n");
  user_pages = ops;
}
} /* namespace moos */

/* C-linkage provider hook, see moosk/alloc.h */
bool moosk_arena_provider(struct moosk_arena *out, size_t min_size) {
  return moos::moosk_arena_provider_impl(out, min_size);
}

