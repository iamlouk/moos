/* ELF64 loader: reads a static ELF from the VFS, maps its PT_LOAD
 * segments + a user stack into a fresh per-task address space and
 * spawns a U-mode task. argv strings are copied onto the user stack
 * (sp points at argc, then argv[] pointers, then NULL). */
#include <stdint.h>

#include "elf.hh"
#include "hal.hh"
#include "mm.hh"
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

/* per-load page cache: segments may share a page (lld emits
 * overlapping PT_LOADs), so a VA mapped twice must reuse its page */
#define LPAGES 128

#define USTACK_PAS_MAX 8 /* pas[] capacity in elf_run */

struct lpage {
  uintptr_t va;
  void *pa;
};

/* map one user page: allocate + zero + map (cached per VA) */
static int map_page(void *as, struct lpage *cache, unsigned *ncache,
                    uintptr_t va, unsigned prot, void **pa_out) {
  va &= ~hal::page_mask;
  for (unsigned i = 0; i < *ncache; i++)
    if (cache[i].va == va) {
      *pa_out = cache[i].pa;
      return 0;
    }
  void *p = mm_page_alloc();
  if (!p)
    return MOOSK_ENOMEM;
  memset(p, 0, hal::page_size);
  int rc = hal::aspace_map(as, va, (uintptr_t)p, prot);
  if (rc) {
    mm_page_free(p);
    return rc;
  }
  if (*ncache < LPAGES) {
    cache[*ncache].va = va;
    cache[*ncache].pa = p;
    (*ncache)++;
  }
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
      !eh->e_phnum || eh->e_phnum > 64 ||
      eh->e_phentsize < sizeof(struct elf64_phdr))
    return MOOSK_ENOEXEC;
  return 0;
}

/* map one PT_LOAD segment into as, copying p_filesz bytes from the
 * file. Pages are pre-zeroed: p_memsz > p_filesz tails come out zero. */
static int load_segment(struct vfs_file *f, void *as, struct lpage *cache,
                        unsigned *ncache, const struct elf64_phdr *ph) {
  if (!ph->p_memsz)
    return 0;
  /* the segment is untrusted input: it must sit inside the user VA
   * window and not wrap. Overflow-safe form — p_memsz is compared
   * against the remaining window, never added to p_vaddr. */
  if (ph->p_vaddr < task_uva_base() ||
      ph->p_memsz > task_uva_top() - ph->p_vaddr || ph->p_filesz > ph->p_memsz)
    return MOOSK_ENOEXEC;
  /* file and vaddr offsets must match in-page (simple loader) */
  if ((ph->p_offset & hal::page_mask) != (ph->p_vaddr & hal::page_mask))
    return MOOSK_ENOEXEC;
  uintptr_t vbase = ph->p_vaddr & ~hal::page_mask;
  size_t inoff = ph->p_vaddr & hal::page_mask;
  size_t npages = (inoff + ph->p_memsz + hal::page_mask) >> hal::page_shift;
  unsigned prot = MMU_PROT_R | MMU_PROT_USER;
  if (ph->p_flags & PF_W)
    prot |= MMU_PROT_W;
  if (ph->p_flags & PF_X)
    prot |= MMU_PROT_X;

  size_t copied = 0;
  for (size_t pg = 0; pg < npages; pg++) {
    void *pa;
    int rc =
        map_page(as, cache, ncache, vbase + pg * hal::page_size, prot, &pa);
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
static int map_stack(void *as, struct lpage *cache, unsigned *ncache,
                     uintptr_t top, size_t npages, void **pas) {
  for (size_t pg = 0; pg < npages; pg++) {
    int rc = map_page(as, cache, ncache, top - (pg + 1) * hal::page_size,
                      MMU_PROT_R | MMU_PROT_W | MMU_PROT_USER, &pas[pg]);
    if (rc)
      return rc;
  }
  return 0;
}

/* pack argv onto the user stack: strings down from the top, then
 * [argc][argv[0..n-1]][NULL] glued at sp (crt0 derives argv from sp,
 * so the array must stay adjacent to the argc slot; sp stays
 * 16-aligned — realignment is safe because arr is derived from the
 * FINAL sp, not from an intermediate cursor). */
#define ARGV_MAX 32      /* strva[] capacity below */
#define USTACK_RESERVE 0x400 /* stack headroom below the argv area */

static int build_argv(uintptr_t top, size_t npages, void **pas, int argc,
                      const char *const *argv, uintptr_t *sp_out,
                      int *narg_out) {
  if (argc > ARGV_MAX)
    return MOOSK_E2BIG; /* no silent truncation */
  uintptr_t cursor = top;
  uintptr_t strva[ARGV_MAX];
  int narg = argc;
  for (int i = narg - 1; i >= 0; i--) {
    size_t len = strlen(argv[i]) + 1;
    cursor -= len;
    if (top - cursor > npages * hal::page_size - USTACK_RESERVE)
      return MOOSK_E2BIG;
    strva[i] = cursor;
    ustack_copy(top, npages, pas, cursor, argv[i], len);
  }
  cursor &= ~0xfUL;
  cursor -= (uintptr_t)(narg + 2) * 8; /* argc + argv[] + NULL */
  cursor &= ~0xfUL;
  uintptr_t sp = cursor;
  uintptr_t arr = sp + 8;

  uint64_t w = (uint64_t)narg;
  ustack_copy(top, npages, pas, sp, &w, 8);
  for (int i = 0; i < narg; i++)
    ustack_copy(top, npages, pas, arr + (uintptr_t)i * 8, &strva[i], 8);
  w = 0;
  ustack_copy(top, npages, pas, arr + (uintptr_t)narg * 8, &w, 8);

  *sp_out = sp;
  *narg_out = narg;
  return 0;
}

int elf_run(const char *path, int argc, const char *const *argv,
            struct task **task_out) {
  char abs[VFS_PATH];
  int rc = task_path(abs, sizeof(abs), path);
  if (rc)
    return rc;

  struct vfs_file f;
  pr_dbg("ld: open '%s'\n", abs);
  rc = vfs_open(abs, VFS_O_RDONLY, &f);
  if (rc)
    return rc;

  struct elf64_ehdr eh;
  void *as;
  struct lpage lpages[LPAGES];
  unsigned nlp;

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
  nlp = 0;

  for (unsigned i = 0; i < eh.e_phnum && !rc; i++) {
    struct elf64_phdr ph;
    rc = rd(&f, &ph, sizeof(ph), eh.e_phoff + (uint64_t)i * eh.e_phentsize);
    if (!rc && ph.p_type == PT_LOAD)
      rc = load_segment(&f, as, lpages, &nlp, &ph);
  }
  if (rc)
    goto fail;

  uintptr_t top;
  size_t npages;
  void *pas[USTACK_PAS_MAX];
  uintptr_t sp;
  int narg;
  struct task *t;

  top = task_ustack_top();
  npages = task_ustack_pages();
  /* TRIPWIRE (permanent): pas[] must hold every stack page — the
   * syscall layer's USTACK_PAGES and this array were once silently
   * coupled */
  if (npages > USTACK_PAS_MAX)
    panic("elf: ustack %zu pages > pas[%d]\n", npages, USTACK_PAS_MAX);
  rc = map_stack(as, lpages, &nlp, top, npages, pas);
  if (rc)
    goto fail;

  rc = build_argv(top, npages, pas, argc, argv, &sp, &narg);
  if (rc)
    goto fail;

  t = task_create_user(argv[0], as, eh.e_entry, sp, narg,
                       (char **)(sp + 8), true);
  if (!t) {
    rc = MOOSK_ENOMEM; /* task or stack allocation failed */
    goto fail;
  }
  *task_out = t;
  vfs_close(&f);
  return 0;

fail:
  load_fail(as);
out:
  vfs_close(&f);
  return rc;
}

static int cmd_run(struct console *con, int argc, const char *const *argv) {
  if (argc < 2) {
    sh_printf(con, "run: need a path\n");
    return -1;
  }
  struct task *t = NULL;
  int rc = elf_run(argv[1], argc - 1, argv + 1, &t);
  if (!rc)
    sh_printf(con, "run: '%s' started\n", argv[1]);
  if (rc) {
    sh_printf(con, "run: '%s' failed: %d\n", argv[1], rc);
    return rc;
  }
  /* foreground: the child owns the console stdin until it exits */
  int code = sched_wait_task(t);
  sh_printf(con, "run: '%s' exited (%d)\n", argv[1], code);
  return code;
}
SHELL_CMD("run", "run a user ELF in the foreground (run <path> [args...])",
          cmd_run);
} /* namespace moos */
