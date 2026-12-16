/* host-user.cc — the host runner's user-page backend. The guest kernel runs
 * natively in this process and has no MMU to switch, so a guest user VA *is*
 * an address in this process: the runner maps it here (the kernel-side
 * allocation path would write the page somewhere the guest never looks).
 *
 * The window is one PROT_NONE reservation (placed above macOS's 4 GiB
 * __PAGEZERO and kept, so no other host allocation can take those VAs) and
 * split into per-load slots: one address space cannot hold two images at
 * the same VAs, which is exactly what spawning a second user process needs.
 *
 * macOS maps in 16 KiB host pages while the guest uses 4 KiB pages, so a
 * host page is the unit for mapping, protecting and dropping: a page is
 * mapped once (never re-mapped under a live neighbour), and its final
 * permissions cover every guest page in it — which is why user.ld puts every
 * segment on a 16 KiB boundary. */
#if defined(__APPLE__) && defined(__aarch64__)
#define _XOPEN_SOURCE 700
#endif
#ifndef MAP_ANON
#define MAP_ANON 0x1000 /* macOS */
#endif

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>

#include "host-bm.hh"

namespace {

/* a user_page_ops table is 5 function pointers: catch a mirror drift here */
static_assert(sizeof(struct hostbm_user_page_ops) == 5 * sizeof(void *));

uint8_t *g_window_base;
size_t g_window_size;

/* one entry per mapped macOS page */
struct host_page {
  void *as;      /* the guest aspace it belongs to (opaque key) */
  uint64_t va;   /* host-page-aligned address */
  uint32_t refs; /* guest pages mapped into this host page */
  unsigned prot; /* final prot; 0 = still writable for the loader */
};
struct host_page g_pages[HOSTBM_USER_PAGES_MAX];
unsigned g_npages;

/* slot ownership: a load's placement base comes from here */
struct host_slot {
  void *as;
  unsigned index;
};
struct host_slot g_slots[HOSTBM_USER_SLOTS];
unsigned g_nslots;

void die(const char *what, uint64_t v) {
  fprintf(stderr, "moos-host: user pages: %s (%#llx)\n", what,
          (unsigned long long)v);
  abort();
}

uint64_t host_page_of(uint64_t va) {
  return va & ~(uint64_t)(HOSTBM_HOST_PAGE - 1);
}

unsigned host_prot(unsigned prot) {
  unsigned p = PROT_READ;
  if (prot & HOSTBM_PROT_W)
    p |= PROT_WRITE;
  if (prot & HOSTBM_PROT_X)
    p |= PROT_EXEC;
  return p;
}

struct host_page *find_page(void *as, uint64_t va) {
  uint64_t hp = host_page_of(va);
  for (unsigned i = 0; i < g_npages; i++)
    if (g_pages[i].va == hp && g_pages[i].as == as)
      return &g_pages[i];
  return nullptr;
}

void drop_page(void *as, uint64_t va) {
  struct host_page *p = find_page(as, va);
  if (!p)
    die("unmap of an untracked page", va);
  if (--p->refs)
    return;
  if (mprotect((void *)(uintptr_t)p->va, HOSTBM_HOST_PAGE, PROT_NONE))
    die("mprotect(PROT_NONE) failed", p->va);
  *p = g_pages[--g_npages]; /* order does not matter: compact by move */
}

uint64_t reserve_base_cb(void *as) {
  if (g_nslots >= HOSTBM_USER_SLOTS)
    die("no free user window slot", HOSTBM_USER_SLOTS);
  g_slots[g_nslots].as = as;
  g_slots[g_nslots].index = g_nslots;
  return (uint64_t)(uintptr_t)(g_window_base +
                               (uint64_t)g_nslots++ * HOSTBM_USER_SLOT_STRIDE);
}

int map_cb(void *as, uint64_t va, unsigned prot, void **kpage) {
  if (va < (uint64_t)(uintptr_t)g_window_base ||
      va >= (uint64_t)(uintptr_t)(g_window_base + g_window_size))
    die("map outside the user window", va);
  struct host_page *p = find_page(as, va);
  if (!p) {
    if (g_npages >= HOSTBM_USER_PAGES_MAX)
      die("host page table full — raise HOSTBM_USER_PAGES_MAX", g_npages);
    uint64_t hp = host_page_of(va);
    /* RW now: the loader writes the segment/argv content through this very
     * address, and macOS forbids a mapping that is both W and X */
    if (mprotect((void *)(uintptr_t)hp, HOSTBM_HOST_PAGE,
                 PROT_READ | PROT_WRITE))
      die("mprotect(RW) failed", hp);
    p = &g_pages[g_npages++];
    p->as = as;
    p->va = hp;
    p->refs = 0;
    p->prot = 0;
  }
  p->refs++;
  *kpage = (void *)(uintptr_t)va; /* no MMU: the guest VA holds the content */
  (void)prot;
  return 0;
}

int protect_cb(void *as, uint64_t va, unsigned prot) {
  struct host_page *p = find_page(as, va);
  if (!p)
    die("protect of an untracked page", va);
  if (p->prot == prot)
    return 0;
  /* TRIPWIRE (permanent): one host page, one permission set — a second prot
   * means the guest layout let two segments share a host page */
  if (p->prot)
    die("conflicting permissions on one host page", p->va);
  if (mprotect((void *)(uintptr_t)p->va, HOSTBM_HOST_PAGE, host_prot(prot)))
    die("mprotect failed", p->va);
  p->prot = prot;
  return 0;
}

void unmap_cb(void *as, uint64_t va) { drop_page(as, va); }

void release_cb(void *as) {
  for (unsigned i = 0; i < g_npages;)
    if (g_pages[i].as == as)
      drop_page(as, g_pages[i].va);
    else
      i++;
  for (unsigned i = 0; i < g_nslots; i++)
    if (g_slots[i].as == as) {
      g_slots[i] = g_slots[--g_nslots];
      return;
    }
}

const struct hostbm_user_page_ops g_ops = {
    .reserve_base = reserve_base_cb,
    .map = map_cb,
    .protect = protect_cb,
    .unmap = unmap_cb,
    .release = release_cb,
};

/* reserve `hint` exactly (no MAP_FIXED: a moved result means the range is
 * taken, and clobbering a live host mapping would corrupt the runner) */
bool reserve_at(uint64_t hint) {
  void *p = mmap((void *)(uintptr_t)hint, HOSTBM_USER_WINDOW_SIZE, PROT_NONE,
                 MAP_PRIVATE | MAP_ANON, -1, 0);
  if (p == MAP_FAILED)
    return false;
  if ((uint64_t)(uintptr_t)p != hint) {
    munmap(p, HOSTBM_USER_WINDOW_SIZE);
    return false;
  }
  g_window_base = (uint8_t *)p;
  g_window_size = HOSTBM_USER_WINDOW_SIZE;
  return true;
}

} /* namespace */

const struct hostbm_user_page_ops *moos_host_bm_user_pages(void) {
  return &g_ops;
}

int moos_host_bm_user_window(uint64_t *base, uint64_t *size) {
  if (!g_window_base) {
    static const uint64_t hints[] = {
        HOSTBM_USER_WINDOW_HINT, 0x1000000000UL, /* 64 GiB */
        0x2000000000UL,                          /* 128 GiB */
        0x4000000000UL,                          /* 256 GiB */
        0x8000000000UL,                          /* 512 GiB */
        0x20000000000UL, /* 2 TiB (past the emulated RAM at 1 TiB) */
    };
    bool ok = false;
    for (unsigned i = 0; i < sizeof(hints) / sizeof(*hints) && !ok; i++)
      ok = reserve_at(hints[i]);
    if (!ok) {
      fprintf(stderr,
              "moos-host: no mapable user VA window (macOS only maps above its "
              "4 GiB __PAGEZERO)\n");
      return 0;
    }
  }
  /* TRIPWIRE (permanent): below __PAGEZERO those VAs are not ours to map */
  if ((uint64_t)(uintptr_t)g_window_base < HOSTBM_USER_MIN_BASE)
    die("user window below the host __PAGEZERO",
        (uint64_t)(uintptr_t)g_window_base);
  *base = (uint64_t)(uintptr_t)g_window_base;
  *size = g_window_size;
  return 1;
}
