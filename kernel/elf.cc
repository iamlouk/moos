/* ELF64 loader: reads a static ELF from the VFS, maps its PT_LOAD
 * segments + a user stack into a fresh per-task address space and
 * spawns a U-mode task. argv strings are copied onto the user stack
 * (sp points at argc, then argv[] pointers, then NULL). */
#include <stdint.h>

#include "elf.hh"
#include "hal.hh"
#include "mm.hh"
#include "moosk/alloc.hh"
#include "moosk/moosk.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "syscall.hh"
#include "util.hh"
#include "vfs.hh"
namespace moos {

#if defined(__riscv)
#define ELF_MACHINE 243 /* EM_RISCV */
#elif defined(__x86_64__)
#define ELF_MACHINE 62 /* EM_X86_64 */
#else
#define ELF_MACHINE 183 /* EM_AARCH64 */
#endif

#define PT_LOAD 1
#define PF_X 1u
#define PF_W 2u
#define PF_R 4u
#define E_TYPE_EXEC 2
#define PHDR_MAX 64 /* e_phnum cap; phs[] in elf_run is sized to this */

struct elf64_ehdr {
  uint8_t e_ident[16];
  uint16_t e_type, e_machine;
  uint32_t e_version;
  uint64_t e_entry, e_phoff, e_shoff;
  uint32_t e_flags;
  uint16_t e_ehsize, e_phentsize, e_phnum;
  uint16_t e_shentsize, e_shnum, e_shstrndx;
};

struct elf64_phdr {
  uint32_t p_type, p_flags;
  uint64_t p_offset, p_vaddr, p_paddr, p_filesz, p_memsz, p_align;
};

#define RD_CHUNK 1024 /* vfs backends cap reads; read in chunks of this */

/* read exactly len bytes at file offset off (vfs backends cap reads) */
static int rd(struct vfs_file *f, void *buf, size_t len, uint64_t off) {
  uint8_t *p = (uint8_t *)buf;
  while (len) {
    size_t chunk = len > RD_CHUNK ? RD_CHUNK : len;
    long n = vfs_read(f, p, chunk, off);
    if (n < 0)
      return (int)n;
    if (n != (long)chunk)
      return MOOSK_EIO; /* short read */
    p += chunk;
    off += chunk;
    len -= chunk;
  }
  return 0;
}

#define USTACK_PAS_MAX 8 /* pas[] capacity in elf_run */

/* per-load page cache: segments may share a page (lld emits overlapping
 * PT_LOADs), so a VA mapped twice must reuse its page. The cache is
 * heap-allocated in elf_run and sized to the load's actual page
 * footprint (sum of PT_LOAD pages + stack pages), capped at LPAGE_MAX.
 * The cap is checked UPFRONT and fails loudly: with a fixed-size cache
 * that silently stopped caching past its end, a large binary failed
 * later with a confusing EEXIST from aspace_map on the first revisited
 * page (round-1 finding F4). */
#define LPAGE_MAX 4096 /* cap: 16 MiB of user pages per load */

struct lpage {
  uintptr_t va;
  void *pa;
};
/* RAII: buf owns the entry array (dtor frees it); e.size() = used entries,
 * e.cap() = capacity */
struct lpage_cache {
  moosk::buf<struct lpage> e;
};

/* map one user page: allocate + zero + map (cached per VA) */
static int map_page(void *as, struct lpage_cache *c, uintptr_t va,
                    unsigned prot, void **pa_out) {
  va &= ~hal::page_mask;
  for (unsigned i = 0; i < c->e.size(); i++)
    if (c->e[i].va == va) {
      *pa_out = c->e[i].pa;
      return 0;
    }
#ifdef MOOSK_HOSTED
  /* host runner: the user VA is a real host address — map the page there
   * directly (pa == va identity; the anonymous mmap zeroes it) */
  void *p = hal::host_map_page(as, va, prot);
  if (!p)
    return MOOSK_ENOMEM;
  int rc = 0;
#else
  void *p = mm_page_alloc();
  if (!p)
    return MOOSK_ENOMEM;
  memset(p, 0, hal::page_size);
  int rc = hal::aspace_map(as, va, (uintptr_t)p, prot);
#endif
  if (rc) {
    /* EEXIST here = the VA was already mapped but is not in the cache,
     * which the upfront sizing in elf_run makes impossible — loud, not
     * a silent wrong mapping */
    if (rc == MOOSK_EEXIST)
      pr_err("elf: va %p already mapped, not in lpage cache (cap %u)\n",
             (void *)va, c->e.cap());
    mm_page_free(p);
    return rc;
  }
  if (c->e.size() >= c->e.cap()) { /* unreachable while the upfront cap holds */
    pr_err("elf: lpage cache full (cap %u) — raise LPAGE_MAX\n", c->e.cap());
    hal::aspace_unmap(as, va, NULL);
    mm_page_free(p);
    return MOOSK_EIO;
  }
  c->e.push(lpage{va, p});
  *pa_out = p;
  return 0;
}

/* kernel alias of a user-stack address (stack pages are ours) */
static char *ustack_kptr(uintptr_t top, size_t npages, void **pas,
                         uintptr_t uva) {
  /* TRIPWIRE (permanent): uva must be inside the stack window. The
   * % npages below would silently alias an out-of-range address onto a
   * stack page, i.e. mask the bug instead of catching it. */
  if (!npages || uva >= top || uva < top - npages * hal::page_size)
    panic("elf: ustack uva %p outside stack [%p,%p)\n", (void *)uva,
          (void *)(top - npages * hal::page_size), (void *)top);
  unsigned pg = (unsigned)((top - uva - 1) >> hal::page_shift) % npages;
  return (char *)pas[pg] + (uva & hal::page_mask);
}

static void ustack_copy(uintptr_t top, size_t npages, void **pas, uintptr_t uva,
                        const void *src, size_t len) {
  const uint8_t *s = (const uint8_t *)src;
  for (size_t i = 0; i < len; i++)
    *ustack_kptr(top, npages, pas, uva + i) = s[i];
}

static void load_fail(void *as) {
  /* loader runs on the kernel map; the fresh space is unmapped by
   * simply destroying it */
  hal::aspace_destroy(as);
}

/* ehdr sanity: ELF64, our machine, EXEC with phdrs we can walk */
static int elf_check(const struct elf64_ehdr *eh) {
  if (eh->e_ident[0] != 0x7f || eh->e_ident[1] != 'E' ||
      eh->e_ident[2] != 'L' || eh->e_ident[3] != 'F' || eh->e_ident[4] != 2)
    return MOOSK_ENOEXEC; /* not ELF64 */
  if (eh->e_type != E_TYPE_EXEC || eh->e_machine != ELF_MACHINE ||
      !eh->e_phnum || eh->e_phnum > PHDR_MAX ||
      eh->e_phentsize < sizeof(struct elf64_phdr))
    return MOOSK_ENOEXEC;
  return 0;
}

/* validate one PT_LOAD phdr (untrusted input: it must sit inside the
 * user VA window and not wrap — p_memsz is compared against the
 * remaining window, never added to p_vaddr; delta is the host runner's
 * per-load base shift, 0 on real hardware) and return its page count.
 * Shared by the cache-sizing pre-pass and load_segment. */
static int phdr_pages(const struct elf64_phdr *ph, uintptr_t delta,
                      size_t *npages_out) {
  if (!ph->p_memsz) {
    *npages_out = 0;
    return 0;
  }
  if (ph->p_vaddr < task_uva_base() || ph->p_vaddr >= task_uva_top())
    return MOOSK_ENOEXEC;
  uintptr_t room = task_uva_top() - ph->p_vaddr; /* > 0, no wrap */
  if (delta >= room || ph->p_memsz > room - delta ||
      ph->p_filesz > ph->p_memsz)
    return MOOSK_ENOEXEC;
  size_t inoff = ph->p_vaddr & hal::page_mask;
  *npages_out = (inoff + ph->p_memsz + hal::page_mask) >> hal::page_shift;
  return 0;
}

/* map one PT_LOAD segment into as, copying p_filesz bytes from the
 * file. Pages are pre-zeroed: p_memsz > p_filesz tails come out zero.
 * delta shifts the whole load inside the user window (host runner only:
 * per-guest base so nested loads don't remap each other). */
static int load_segment(struct vfs_file *f, void *as, struct lpage_cache *c,
                        const struct elf64_phdr *ph, uintptr_t delta) {
  size_t npages;
  int rc = phdr_pages(ph, delta, &npages);
  if (rc)
    return rc;
  if (!npages)
    return 0;
  /* file and vaddr offsets must match in-page (simple loader) */
  if ((ph->p_offset & hal::page_mask) != (ph->p_vaddr & hal::page_mask))
    return MOOSK_ENOEXEC;
  uintptr_t vbase = (ph->p_vaddr & ~hal::page_mask) + delta;
  size_t inoff = ph->p_vaddr & hal::page_mask;
  unsigned prot = MMU_PROT_R | MMU_PROT_USER;
  if (ph->p_flags & PF_W)
    prot |= MMU_PROT_W;
  if (ph->p_flags & PF_X)
    prot |= MMU_PROT_X;

  size_t copied = 0;
  for (size_t pg = 0; pg < npages; pg++) {
    void *pa;
    int rc = map_page(as, c, vbase + pg * hal::page_size, prot, &pa);
    if (rc)
      return rc;
    size_t off = pg ? 0 : inoff;
    size_t cap = hal::page_size - off;
    size_t want = (size_t)ph->p_filesz - copied;
    if (want > cap)
      want = cap;
    if (want) {
      rc = rd(f, (char *)pa + off, want, ph->p_offset + copied);
      if (rc)
        return rc;
      copied += want;
    }
  }
  return 0;
}

/* map the user-stack pages below top; pas gets the page pointers */
static int map_stack(void *as, struct lpage_cache *c, uintptr_t top,
                     size_t npages, void **pas) {
  for (size_t pg = 0; pg < npages; pg++) {
    int rc = map_page(as, c, top - (pg + 1) * hal::page_size,
                      MMU_PROT_R | MMU_PROT_W | MMU_PROT_USER, &pas[pg]);
    if (rc)
      return rc;
  }
  return 0;
}

/* pack argv onto the user stack: the argument bytes down from the top,
 * then [argc][argv[0..n-1]][{0,0}] glued at sp. Each argv entry is a
 * moosk::strref (ptr + len, 16 bytes) — the guest ABI is length-prefixed
 * too, so no argument is NUL-terminated and nothing scans for one. crt0
 * derives argv from sp, so the array must stay adjacent to the argc slot;
 * sp stays 16-aligned (realignment is safe because arr is derived from
 * the FINAL sp, not from an intermediate cursor). */
#define ARGV_MAX 32          /* strva[] capacity below */
#define USTACK_RESERVE 0x400 /* stack headroom below the argv area */
#define ARGV_ENTRY 16        /* sizeof(moosk::strref) on LP64 */

static int build_argv(uintptr_t top, size_t npages, void **pas, int argc,
                      const moosk::strref *argv, uintptr_t *sp_out,
                      int *narg_out) {
  if (argc > ARGV_MAX)
    return MOOSK_E2BIG; /* no silent truncation */
  uintptr_t cursor = top;
  uintptr_t strva[ARGV_MAX];
  int narg = argc;
  for (int i = narg - 1; i >= 0; i--) {
    size_t len = argv[i].size();
    cursor -= len;
    if (top - cursor > npages * hal::page_size - USTACK_RESERVE)
      return MOOSK_E2BIG;
    strva[i] = cursor;
    ustack_copy(top, npages, pas, cursor, argv[i].data(), len);
  }
  cursor &= ~0xfUL;
  cursor -= (uintptr_t)(narg + 1) * ARGV_ENTRY; /* argv[] + terminator */
  cursor &= ~0xfUL;
  uintptr_t sp = cursor;
  uintptr_t arr = sp + 8;

  uint64_t w = (uint64_t)narg;
  ustack_copy(top, npages, pas, sp, &w, 8);
  for (int i = 0; i < narg; i++) {
    uint64_t entry[2] = {strva[i], (uint64_t)argv[i].size()};
    ustack_copy(top, npages, pas, arr + (uintptr_t)i * ARGV_ENTRY, entry,
                ARGV_ENTRY);
  }
  uint64_t zero[2] = {0, 0};
  ustack_copy(top, npages, pas, arr + (uintptr_t)narg * ARGV_ENTRY, zero,
              ARGV_ENTRY);

  *sp_out = sp;
  *narg_out = narg;
  return 0;
}

int elf_run(moosk::strref path, int argc, const moosk::strref *argv,
            struct task **task_out, const long *dup_fd,
            const struct vfs_file *dup_file) {
  moosk::string abs;
  long n = task_path(abs, path);
  if (n < 0)
    return (int)n;
  moosk::strref absref = abs.ref();

  struct vfs_file f;
  pr_dbg("ld: open '%v'\n", absref.arg());
  int rc = vfs_open(absref, VFS_O_RDONLY, &f);
  if (rc)
    return rc;

  struct elf64_ehdr eh;
  void *as;
  struct lpage_cache cache = {};
  struct elf64_phdr phs[PHDR_MAX];
  size_t total;
  uintptr_t delta = 0; /* host runner: per-load base (MOOSK_HOSTED) */

  rc = rd(&f, &eh, sizeof(eh), 0);
  if (!rc)
    rc = elf_check(&eh);
  if (rc)
    goto out;

  as = hal::aspace_create();
  if (!as) {
    rc = MOOSK_ENOMEM;
    goto out;
  }

#ifdef MOOSK_HOSTED
  /* host runner: one shared host address space, so each load gets its
   * own randomized base inside the user window — a nested/duplicate
   * guest spawn then maps fresh pages instead of remapping ours. Picked
   * BEFORE the phdr validation so the window check sees the shifted
   * segment addresses. */
  delta = hal::host_next_load_delta();
#endif

  /* read all phdrs once, then size the page cache to the actual
   * footprint: distinct pages <= sum of PT_LOAD pages + stack pages.
   * Beyond LPAGE_MAX the load fails LOUDLY here (a fixed-size cache
   * that silently stopped caching used to fail later with a confusing
   * EEXIST on the first revisited page — round-1 finding F4). */
  for (unsigned i = 0; i < eh.e_phnum && !rc; i++)
    rc = rd(&f, &phs[i], sizeof(phs[i]),
            eh.e_phoff + (uint64_t)i * eh.e_phentsize);
  if (rc)
    goto fail;
  total = task_ustack_pages();
  for (unsigned i = 0; i < eh.e_phnum && !rc; i++) {
    if (phs[i].p_type != PT_LOAD)
      continue;
    size_t np;
    rc = phdr_pages(&phs[i], delta, &np);
    if (!rc)
      total += np; /* per-segment window check keeps each np sane */
  }
  if (rc)
    goto fail;
  if (total > LPAGE_MAX) {
    pr_err("elf: '%v': %zu user pages > LPAGE_MAX (%d)\n", absref.arg(), total,
           LPAGE_MAX);
    rc = MOOSK_E2BIG;
    goto fail;
  }
  cache.e.resize(total ? total : 1);
  if (!cache.e.data()) {
    rc = MOOSK_ENOMEM;
    goto fail;
  }

  for (unsigned i = 0; i < eh.e_phnum && !rc; i++)
    if (phs[i].p_type == PT_LOAD)
      rc = load_segment(&f, as, &cache, &phs[i], delta);
#ifdef MOOSK_HOSTED
  if (!rc)
    hal::host_finish_exec(as); /* flip text pages RW -> R|X (host W^X) */
#endif
  if (rc)
    goto fail;

  uintptr_t top;
  size_t npages;
  void *pas[USTACK_PAS_MAX];
  uintptr_t sp;
  int narg;
  struct task *t;

  top = task_ustack_top() + delta;
  npages = task_ustack_pages();
  /* TRIPWIRE (permanent): pas[] must hold every stack page — the
   * syscall layer's USTACK_PAGES and this array were once silently
   * coupled */
  if (npages > USTACK_PAS_MAX)
    panic("elf: ustack %zu pages > pas[%d]\n", npages, USTACK_PAS_MAX);
  rc = map_stack(as, &cache, top, npages, pas);
  if (rc)
    goto fail;

  rc = build_argv(top, npages, pas, argc, argv, &sp, &narg);
  if (rc)
    goto fail;

  t = task_create_user(argv[0], as, eh.e_entry + delta, sp, narg, sp + 8, true,
                       dup_fd, dup_file);
  if (!t) {
    rc = MOOSK_ENOMEM; /* task or stack allocation failed */
    goto fail;
  }
#ifdef MOOSK_HOSTED
  t->uva_delta = delta; /* the runner patches the guest trampoline slot
                           at sym + delta (see host-sched.cc) */
#endif
  *task_out = t;
  vfs_close(&f);
  return 0;

fail:
  load_fail(as);
out:
  vfs_close(&f);
  return rc;
}

SHELL_CMD("run", "run a user ELF in the foreground (run <path> [args...])",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (argc < 2) {
              sh_printf(con, "run: need a path\n");
              return -1;
            }
            struct task *t = NULL;
            int rc = elf_run(argv[1], argc - 1, argv + 1, &t, NULL, NULL);
            if (!rc)
              sh_printf(con, "run: '%v' started\n", argv[1].arg());
            if (rc) {
              sh_printf(con, "run: '%v' failed: %d\n", argv[1].arg(), rc);
              return rc;
            }
            /* foreground: the child owns the console stdin until it exits */
            int code = sched_wait_task(t);
            sh_printf(con, "run: '%v' exited (%d)\n", argv[1].arg(), code);
            return code;
          });
} /* namespace moos */
