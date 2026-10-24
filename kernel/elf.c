/* ELF64 loader: reads a static ELF from the VFS, maps its PT_LOAD
 * segments + a user stack into a fresh per-task address space and
 * spawns a U-mode task. argv strings are copied onto the user stack
 * (sp points at argc, then argv[] pointers, then NULL). */
#include <stdint.h>

#include "elf.h"
#include "mach.h"
#include "mm.h"
#include "moosk.h"
#include "printk.h"
#include "sched.h"
#include "shell.h"
#include "syscall.h"
#include "util.h"
#include "vfs.h"

#if defined(__riscv)
#define ELF_MACHINE 243 /* EM_RISCV */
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

/* read exactly len bytes at file offset off (vfs backends cap reads) */
static int rd(struct vfs_file *f, void *buf, size_t len, uint64_t off) {
  uint8_t *p = buf;
  while (len) {
    size_t chunk = len > 1024 ? 1024 : len;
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

struct lpage {
  uintptr_t va;
  void *pa;
};

/* map one user page: allocate + zero + map (cached per VA) */
static int map_page(void *as, struct lpage *cache, unsigned *ncache,
                    uintptr_t va, unsigned prot, void **pa_out) {
  va &= ~MACH_PAGE_MASK;
  for (unsigned i = 0; i < *ncache; i++)
    if (cache[i].va == va) {
      *pa_out = cache[i].pa;
      return 0;
    }
  void *p = mm_page_alloc();
  if (!p)
    return MOOSK_ENOMEM;
  memset(p, 0, MACH_PAGE_SIZE);
  int rc = mach_aspace_map(as, va, (uintptr_t)p, prot);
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
  if (!npages)
    return NULL;
  unsigned pg = (unsigned)((top - uva - 1) >> 12) % npages;
  return (char *)pas[pg] + (uva & MACH_PAGE_MASK);
}

static void ustack_copy(uintptr_t top, size_t npages, void **pas, uintptr_t uva,
                        const void *src, size_t len) {
  const uint8_t *s = src;
  for (size_t i = 0; i < len; i++)
    *ustack_kptr(top, npages, pas, uva + i) = s[i];
}

static void load_fail(void *as) {
  /* loader runs on the kernel map; the fresh space is unmapped by
   * simply destroying it */
  mach_aspace_destroy(as);
}

int elf_run(const char *path, int argc, char **argv, struct task **task_out) {
  char abs[VFS_PATH];
  int rc = task_path(abs, sizeof(abs), path);
  if (rc)
    return rc;

  struct vfs_file f;
  pr_dbg("ld: open '%s' rc=%d\n", abs, rc);
  rc = vfs_open(abs, VFS_O_RDONLY, &f);
  if (rc)
    return rc;

  struct elf64_ehdr eh;
  rc = rd(&f, &eh, sizeof(eh), 0);
  pr_dbg("ld: ehdr rc=%d\n", rc);
  if (!rc &&
      (eh.e_ident[0] != 0x7f || eh.e_ident[1] != 'E' || eh.e_ident[2] != 'L' ||
       eh.e_ident[3] != 'F' || eh.e_ident[4] != 2))
    rc = MOOSK_ENOEXEC; /* not ELF64 */
  if (!rc &&
      (eh.e_type != E_TYPE_EXEC || eh.e_machine != ELF_MACHINE || !eh.e_phnum ||
       eh.e_phnum > 64 || eh.e_phentsize < sizeof(struct elf64_phdr)))
    rc = MOOSK_ENOEXEC;
  if (rc)
    goto out;

  void *as = mach_aspace_create();
  if (!as) {
    rc = MOOSK_ENOMEM;
    goto out;
  }
  struct lpage lpages[LPAGES];
  unsigned nlp = 0;

  for (unsigned i = 0; i < eh.e_phnum && !rc; i++) {
    struct elf64_phdr ph;
    rc = rd(&f, &ph, sizeof(ph), eh.e_phoff + (uint64_t)i * eh.e_phentsize);
    if (rc)
      break;
    if (ph.p_type != PT_LOAD || !ph.p_memsz)
      continue;

    /* file and vaddr offsets must match in-page (simple loader) */
    if ((ph.p_offset & MACH_PAGE_MASK) != (ph.p_vaddr & MACH_PAGE_MASK)) {
      rc = MOOSK_ENOEXEC;
      break;
    }
    uintptr_t vbase = ph.p_vaddr & ~MACH_PAGE_MASK;
    size_t inoff = ph.p_vaddr & MACH_PAGE_MASK;
    size_t npages = (inoff + ph.p_memsz + MACH_PAGE_MASK) >> MACH_PAGE_SHIFT;
    unsigned prot = MMU_PROT_R | MMU_PROT_USER;
    if (ph.p_flags & PF_W)
      prot |= MMU_PROT_W;
    if (ph.p_flags & PF_X)
      prot |= MMU_PROT_X;

    /* pages are pre-zeroed: p_memsz > p_filesz tails come out zero */
    size_t copied = 0;
    for (size_t pg = 0; pg < npages && !rc; pg++) {
      void *pa;
      rc = map_page(as, lpages, &nlp, vbase + pg * MACH_PAGE_SIZE, prot, &pa);
      if (rc) {
        pr_dbg("ld: map va=%p rc=%d\n", (void *)(vbase + pg * MACH_PAGE_SIZE),
               rc);
        break;
      }
      size_t off = pg ? 0 : inoff;
      size_t cap = MACH_PAGE_SIZE - off;
      size_t want = (size_t)ph.p_filesz - copied;
      if (want > cap)
        want = cap;
      if (want) {
        rc = rd(&f, (char *)pa + off, want, ph.p_offset + copied);
        copied += want;
      }
    }
  }
  if (rc) {
    pr_dbg("ld: ptload rc=%d\n", rc);
    load_fail(as);
    goto out;
  }

  /* user stack: a few pages below the top */
  uintptr_t top = task_ustack_top();
  size_t npages = task_ustack_pages();
  void *pas[8];
  for (size_t pg = 0; pg < npages; pg++) {
    rc = map_page(as, lpages, &nlp, top - (pg + 1) * MACH_PAGE_SIZE,
                  MMU_PROT_R | MMU_PROT_W | MMU_PROT_USER, &pas[pg]);
    if (rc) {
      pr_dbg("ld: stack map rc=%d\n", rc);
      load_fail(as);
      goto out;
    }
  }

  /* argv: strings packed down from the stack top, then below them
   * [argc][argv[0..argc-1]][NULL]; sp -> argc, a1 = &argv[0] */
  uintptr_t cursor = top;
  uintptr_t strva[32];
  int narg = argc > 32 ? 32 : argc;
  for (int i = narg - 1; i >= 0; i--) {
    size_t len = strlen(argv[i]) + 1;
    cursor -= len;
    if (top - cursor > npages * MACH_PAGE_SIZE - 0x400) {
      rc = MOOSK_E2BIG;
      break;
    }
    strva[i] = cursor;
    ustack_copy(top, npages, pas, cursor, argv[i], len);
  }
  if (!rc) {
    /* sp: [argc][argv[0..narg-1]][NULL], argv = sp+8 (crt0 derives it
     * from sp, so the array must stay glued to the argc slot). The
     * block sits BELOW the packed strings and sp stays 16-aligned:
     * realignment is safe here because arr is derived from the FINAL
     * sp, not from an intermediate cursor. */
    cursor &= ~0xfUL;
    cursor -= (uintptr_t)(narg + 2) * 8; /* argc + argv[] + NULL */
    cursor &= ~0xfUL;
    uintptr_t sp = cursor;
    uintptr_t arr = sp + 8;

    uint64_t w;
    w = (uint64_t)narg;
    ustack_copy(top, npages, pas, sp, &w, 8);
    for (int i = 0; i < narg; i++)
      ustack_copy(top, npages, pas, arr + (uintptr_t)i * 8, &strva[i], 8);
    w = 0;
    ustack_copy(top, npages, pas, arr + (uintptr_t)narg * 8, &w, 8);

    struct task *t =
        task_create_user(argv[0], as, eh.e_entry, sp, narg, (char **)(arr),
                         true);
    if (t) {
      *task_out = t;
      sh_printf("run: '%s' started\n", argv[0]);
      vfs_close(&f);
      return 0;
    }
    rc = MOOSK_ENOMEM; /* task or stack allocation failed */
  }
  load_fail(as);

out:
  vfs_close(&f);
  return rc;
}

static int cmd_run(int argc, char **argv) {
  if (argc < 2) {
    sh_printf("run: need a path\n");
    return -1;
  }
  struct task *t = NULL;
  int rc = elf_run(argv[1], argc - 1, argv + 1, &t);
  if (rc) {
    sh_printf("run: '%s' failed: %d\n", argv[1], rc);
    return rc;
  }
  /* foreground: the child owns the console stdin until it exits */
  int code = sched_wait_task(t);
  sh_printf("run: '%s' exited (%d)\n", argv[1], code);
  return code;
}
SHELL_CMD("run", "run a user ELF in the foreground (run <path> [args...])",
          cmd_run);
