/* ELF64 loader: reads a static ELF from the VFS, maps its PT_LOAD
 * segments + a user stack into a fresh per-task address space and
 * spawns a U-mode task. argv strings are copied onto the user stack
 * (sp points at argc, then argv[] pointers, then NULL).
 *
 * Images are position independent: an ET_DYN image linked at base 0 is
 * placed at the base the platform picks for the task and self-relocated from
 * .rela.dyn before the first instruction runs (no dynamic linker, no shared
 * objects: only R_*_RELATIVE is accepted). A fixed-address image is rejected
 * by name — mapping one at its own VAs is exactly what a host process cannot
 * do, and nothing in-tree links that way any more. */
#include <stdint.h>

#include "config.hh"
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
#define PT_DYNAMIC 2
#define PF_X 1u
#define PF_W 2u
#define PF_R 4u
#define E_TYPE_EXEC 2
#define E_TYPE_DYN 3
#define ELF_MAGIC 0x7f /* e_ident[0] of every ELF file */

/* the only relocation type a static position-independent image may need:
 * R_<arch>_RELATIVE (word32 = base + addend) */
#if defined(__riscv)
#define R_RELATIVE 3 /* R_RISCV_RELATIVE */
#elif defined(__x86_64__)
#define R_RELATIVE 8 /* R_X86_64_RELATIVE */
#else
#define R_RELATIVE 1027 /* R_AARCH64_RELATIVE */
#endif

/* .dynamic tags we consume or must reject (ELF gABI) */
#define DT_NULL 0
#define DT_NEEDED 1
#define DT_PLTRELSZ 2
#define DT_RELA 7
#define DT_RELASZ 8
#define DT_RELAENT 9
#define DT_REL 17
#define DT_RELSZ 18
#define DT_JMPREL 23
#define DT_RELRSZ 35
#define DT_RELR 36
/* e_phnum cap; phs[] in elf_run is sized to this */
#define PHDR_MAX cfg::elf_phdr_max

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

struct elf64_dyn {
  int64_t d_tag;
  uint64_t d_val;
};

struct elf64_rela {
  uint64_t r_offset, r_info;
  int64_t r_addend;
};

/* vfs backends cap reads; read in chunks of this */
#define RD_CHUNK cfg::elf_rd_chunk

/* read exactly len bytes at file offset off (vfs backends cap reads) */
static int rd(struct vfs_file *f, void *buf, size_t len, uint64_t off) {
  uint8_t *p = (uint8_t *)buf;
  while (len) {
    size_t chunk = len > RD_CHUNK ? RD_CHUNK : len;
    long n = vfs_read(f, p, chunk, off);
    if (n < 0)
      return (int)n;
    if (n != (long)chunk) {
      pr_err("elf: truncated image: wanted %zu bytes at offset %llu, got %ld\n",
             chunk, (unsigned long long)off, n);
      return MOOSK_EIO;
    }
    p += chunk;
    off += chunk;
    len -= chunk;
  }
  return 0;
}

#define USTACK_PAS_MAX cfg::elf_ustack_pas_max /* pas[] capacity in elf_run */

/* per-load page cache: lld emits overlapping PT_LOADs, so a VA mapped
 * twice must reuse its page. Sized to the load's footprint, capped at
 * LPAGE_MAX, checked UPFRONT so a big binary fails loudly here instead
 * of later with a confusing EEXIST from aspace_map (round-1 finding F4). */
#define LPAGE_MAX cfg::elf_lpage_max /* cap: 16 MiB of user pages per load */

struct lpage {
  uintptr_t va;
  void *pa; /* kernel-writable alias (the physical page, or va itself) */
  unsigned prot;
};
/* RAII: buf owns the entry array (dtor frees it); e.size() = used entries,
 * e.cap() = capacity */
struct lpage_cache {
  moosk::buf<struct lpage> e;
};

/* kernel alias of a already-loaded image address, NULL when unmapped */
static void *image_kptr(struct lpage_cache *c, uintptr_t va) {
  uintptr_t page = va & ~hal::page_mask;
  for (unsigned i = 0; i < c->e.size(); i++)
    if (c->e[i].va == page)
      return (char *)c->e[i].pa + (va & hal::page_mask);
  return NULL;
}

/* copy len bytes out of the image at user VA va (page-straddling safe) */
static int image_copy(struct lpage_cache *c, void *dst, uintptr_t va,
                      size_t len) {
  uint8_t *d = (uint8_t *)dst;
  for (size_t i = 0; i < len; i++) {
    const char *k = (const char *)image_kptr(c, va + i);
    if (!k)
      return MOOSK_ENOEXEC;
    d[i] = *k;
  }
  return 0;
}

/* map one user page (cached per VA, first segment's prot wins) */
static int map_page(void *as, struct lpage_cache *c, uintptr_t va,
                    unsigned prot, void **pa_out) {
  va &= ~hal::page_mask;
  for (unsigned i = 0; i < c->e.size(); i++)
    if (c->e[i].va == va) {
      *pa_out = c->e[i].pa;
      return 0;
    }
  if (c->e.size() >= c->e.cap()) { /* unreachable while the upfront cap holds */
    pr_err("elf: lpage cache full (cap %u) — raise LPAGE_MAX\n", c->e.cap());
    return MOOSK_EIO;
  }
  void *p;
  int rc = hal::user_pages->map(as, va, prot, &p);
  if (rc) {
    /* EEXIST here = the VA was already mapped but is not in the cache,
     * which the upfront sizing in elf_run makes impossible — loud, not
     * a silent wrong mapping */
    if (rc == MOOSK_EEXIST)
      pr_err("elf: va %p already mapped, not in lpage cache (cap %u)\n",
             (void *)va, c->e.cap());
    return rc;
  }
  c->e.push(lpage{va, p, prot});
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
  /* the loader runs on the kernel map; the fresh space is dropped by its
   * backend (which also hands the placement base back) */
  hal::user_pages->release(as);
  hal::aspace_destroy(as);
}

/* ehdr sanity: ELF64, our machine, EXEC or DYN with phdrs we can walk */
static int elf_check(const struct elf64_ehdr *eh) {
  if (eh->e_ident[0] != ELF_MAGIC || eh->e_ident[1] != 'E' ||
      eh->e_ident[2] != 'L' || eh->e_ident[3] != 'F' || eh->e_ident[4] != 2)
    return MOOSK_ENOEXEC; /* not ELF64 */
  if ((eh->e_type != E_TYPE_EXEC && eh->e_type != E_TYPE_DYN) ||
      eh->e_machine != ELF_MACHINE || !eh->e_phnum || eh->e_phnum > PHDR_MAX ||
      eh->e_phentsize < sizeof(struct elf64_phdr))
    return MOOSK_ENOEXEC;
  return 0;
}

/* A user image must be a PIE: ET_DYN with its first segment at link base 0.
 * Anything else names the offending e_type / p_vaddr and fails the load. */
static int elf_check_pie(const struct elf64_ehdr *eh,
                         const struct elf64_phdr *phs) {
  uint64_t first = 0;
  bool any = false;
  for (unsigned i = 0; i < eh->e_phnum; i++)
    if (phs[i].p_type == PT_LOAD && (!any || phs[i].p_vaddr < first)) {
      first = phs[i].p_vaddr;
      any = true;
    }
  if (!any) {
    pr_err("elf: no PT_LOAD segment\n");
    return MOOSK_ENOEXEC;
  }
  if (eh->e_type == E_TYPE_DYN && !first)
    return 0;
  pr_err("elf: not position independent: e_type=%u first PT_LOAD p_vaddr=%llx"
         " (user images must be ET_DYN=%u linked at base 0)\n",
         (unsigned)eh->e_type, (unsigned long long)first, (unsigned)E_TYPE_DYN);
  return MOOSK_ENOEXEC;
}

/* The largest PT_LOAD alignment the placement layers honour; in-tree images
 * ask for 64 KiB, and a wild p_align must fail the load, not the base
 * alignment tripwire in elf_run (which is a kernel-bug panic). */
#define ELF_P_ALIGN_MAX (256u * 1024u)

/* p_align must be 0, 1 or a power of two (ELF gABI) and within reach */
static int elf_check_align(const struct elf64_phdr *phs, unsigned n) {
  for (unsigned i = 0; i < n; i++) {
    uint64_t a = phs[i].p_align;
    if (phs[i].p_type != PT_LOAD || a <= 1)
      continue;
    if ((a & (a - 1)) || a > ELF_P_ALIGN_MAX) {
      pr_err("elf: bad PT_LOAD p_align %llx (must be 0, 1 or a power of two "
             "<= %u)\n",
             (unsigned long long)a, ELF_P_ALIGN_MAX);
      return MOOSK_ENOEXEC;
    }
  }
  return 0;
}

/* Overlapping PT_LOADs are legal (the end of one segment and the start of the
 * next can share a page) only while they agree on which file bytes land
 * where, i.e. off - vaddr matches over the shared range. */
static int elf_check_overlap(const struct elf64_phdr *phs, unsigned n) {
  for (unsigned i = 0; i < n; i++) {
    if (phs[i].p_type != PT_LOAD || !phs[i].p_filesz)
      continue;
    uint64_t i_end = phs[i].p_vaddr + phs[i].p_filesz;
    if (i_end < phs[i].p_vaddr)
      continue; /* wraps: phdr_pages rejects that segment */
    for (unsigned j = i + 1; j < n; j++) {
      if (phs[j].p_type != PT_LOAD || !phs[j].p_filesz)
        continue;
      uint64_t j_end = phs[j].p_vaddr + phs[j].p_filesz;
      if (j_end < phs[j].p_vaddr)
        continue;
      if (phs[j].p_vaddr >= i_end || phs[i].p_vaddr >= j_end)
        continue; /* disjoint file-backed ranges */
      if ((int64_t)(phs[i].p_offset - phs[i].p_vaddr) !=
          (int64_t)(phs[j].p_offset - phs[j].p_vaddr)) {
        pr_err("elf: overlapping PT_LOADs disagree on file offsets "
               "(p_vaddr %llx/%llx)\n",
               (unsigned long long)phs[i].p_vaddr,
               (unsigned long long)phs[j].p_vaddr);
        return MOOSK_ENOEXEC;
      }
    }
  }
  return 0;
}

/* Untrusted (vaddr, len) placed at `base`: it must land inside the user VA
 * window and not wrap — len is compared against the remaining room, never
 * added to the address. `base` 0 = a fixed-address image (vaddr is
 * absolute); otherwise vaddr is relative to it. */
static int uva_check(uintptr_t base, uint64_t vaddr, uint64_t len,
                     uintptr_t *out) {
  uintptr_t lo = task_uva_base(), hi = task_uva_top();
  if (!base) {
    if (vaddr < lo || vaddr > hi || len > hi - vaddr)
      return MOOSK_ENOEXEC;
    *out = (uintptr_t)vaddr;
    return 0;
  }
  if (base < lo || base >= hi) /* platform bug, not user input */
    panic("elf: load base %p outside the user window [%p,%p)\n", (void *)base,
          (void *)lo, (void *)hi);
  uintptr_t room = hi - base; /* > 0 */
  if (vaddr >= room || len > room - vaddr)
    return MOOSK_ENOEXEC;
  *out = base + (uintptr_t)vaddr;
  return 0;
}

/* validate one PT_LOAD phdr (untrusted input: it must sit inside the
 * user VA window and not wrap) and return its page count. Shared by the
 * cache-sizing pre-pass and load_segment. */
static int phdr_pages(uintptr_t base, const struct elf64_phdr *ph,
                      size_t *npages_out) {
  if (!ph->p_memsz) {
    *npages_out = 0;
    return 0;
  }
  if (ph->p_filesz > ph->p_memsz)
    return MOOSK_ENOEXEC;
  uintptr_t va;
  int rc = uva_check(base, ph->p_vaddr, ph->p_memsz, &va);
  if (rc)
    return rc;
  size_t inoff = va & hal::page_mask;
  size_t npages = (inoff + ph->p_memsz + hal::page_mask) >> hal::page_shift;
  /* the last page must stay inside the window too */
  uintptr_t last;
  rc = uva_check(base, ph->p_vaddr + ph->p_memsz - 1, 1, &last);
  if (rc)
    return rc;
  *npages_out = npages;
  return 0;
}

/* map one PT_LOAD segment into as, copying p_filesz bytes from the
 * file. Pages are pre-zeroed: p_memsz > p_filesz tails come out zero. */
static int load_segment(struct vfs_file *f, void *as, struct lpage_cache *c,
                        const struct elf64_phdr *ph, uintptr_t base) {
  size_t npages;
  int rc = phdr_pages(base, ph, &npages);
  if (rc)
    return rc;
  if (!npages)
    return 0;
  /* file and vaddr offsets must match in-page (simple loader) */
  if ((ph->p_offset & hal::page_mask) != (ph->p_vaddr & hal::page_mask))
    return MOOSK_ENOEXEC;
  uintptr_t va;
  if ((rc = uva_check(base, ph->p_vaddr, 0, &va)))
    return rc;
  uintptr_t vbase = va & ~hal::page_mask;
  size_t inoff = va & hal::page_mask;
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

/* pack argv onto the user stack: argument bytes down from the top, then
 * [argc][argv[0..n-1]][{0,0}] glued at sp, each entry a moosk::strref
 * (length-prefixed, like the guest ABI). crt0 derives argv from sp, so
 * the array must stay adjacent to the argc slot and sp 16-aligned. */
#define ARGV_MAX cfg::elf_argv_max /* strva[] capacity below */
#define USTACK_RESERVE 0x400       /* stack headroom below the argv area */
#define ARGV_ENTRY 16              /* sizeof(moosk::strref) on LP64 */

static int build_argv(uintptr_t top, size_t npages, void **pas, int argc,
                      const moosk::strref *argv, uintptr_t *sp_out,
                      int *narg_out) {
  if (argc < 0 || (unsigned)argc > ARGV_MAX)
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
  /* layout from the top down: [strings][argv[] + terminator][argc]. sp is
   * aligned DOWN from (string bottom - array size), so the array can never
   * reach into the strings — the old code aligned the string bottom down
   * first and then subtracted, which let the array's end overlap the lowest
   * string by up to 8 bytes whenever the string bytes mod 16 exceeded 8. */
  uintptr_t strbot = cursor;
  size_t arrbytes =
      8 + (size_t)(narg + 1) * ARGV_ENTRY; /* argc + argv + term */
  uintptr_t sp = (strbot - arrbytes) & ~0xfUL;
  if (top - sp > npages * hal::page_size - USTACK_RESERVE)
    return MOOSK_E2BIG;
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

/* Apply the image's own dynamic relative relocations: every entry must be
 * an R_<arch>_RELATIVE (value = load base + addend), which is all a static
 * position-independent image needs when it is not loaded at its link
 * address. Anything else (PLT/JUMP_SLOT, REL, packed RELR, DT_NEEDED) means
 * the image needs a real dynamic linker: reject it loudly instead of
 * loading something that will crash later. */
static int relocate(struct lpage_cache *c, const struct elf64_phdr *dyn,
                    uintptr_t base) {
  uintptr_t dyn_va;
  int rc = uva_check(base, dyn->p_vaddr, dyn->p_memsz, &dyn_va);
  if (rc)
    return rc;
  uint64_t rela = 0, relasz = 0;
  for (size_t off = 0; off + sizeof(struct elf64_dyn) <= dyn->p_memsz;
       off += sizeof(struct elf64_dyn)) {
    struct elf64_dyn d;
    rc = image_copy(c, &d, dyn_va + off, sizeof(d));
    if (rc)
      return rc;
    if (d.d_tag == DT_NULL)
      break;
    switch (d.d_tag) {
    case DT_RELA:
      rela = d.d_val;
      break;
    case DT_RELASZ:
      relasz = d.d_val;
      break;
    case DT_RELAENT:
      if (d.d_val != sizeof(struct elf64_rela)) {
        pr_err("elf: DT_RELAENT %llu != %zu\n", (unsigned long long)d.d_val,
               sizeof(struct elf64_rela));
        return MOOSK_ENOEXEC;
      }
      break;
    case DT_NEEDED:
    case DT_PLTRELSZ:
    case DT_REL:
    case DT_RELSZ:
    case DT_JMPREL:
    case DT_RELRSZ:
    case DT_RELR:
      if (!d.d_val)
        break; /* a zero tag is "absent" */
      pr_err("elf: dynamic tag %lld needs a dynamic linker\n",
             (long long)d.d_tag);
      return MOOSK_ENOEXEC;
    default:
      break; /* hash/symtab/debug tags: nothing to do for a static image */
    }
  }
  if (!relasz)
    return 0;
  if (!rela || relasz % sizeof(struct elf64_rela)) {
    pr_err("elf: bad .rela.dyn (addr %llx, size %llu)\n",
           (unsigned long long)rela, (unsigned long long)relasz);
    return MOOSK_ENOEXEC;
  }
  uintptr_t rela_va;
  rc = uva_check(base, rela, relasz, &rela_va);
  if (rc)
    return rc;
  for (uint64_t off = 0; off < relasz; off += sizeof(struct elf64_rela)) {
    struct elf64_rela r;
    rc = image_copy(c, &r, rela_va + off, sizeof(r));
    if (rc)
      return rc;
    uint32_t type = (uint32_t)r.r_info;
    uint64_t sym = r.r_info >> 32;
    if (type != R_RELATIVE || sym) {
      pr_err("elf: unsupported relocation type %u (symbol %llu)\n", type,
             (unsigned long long)sym);
      return MOOSK_ENOEXEC;
    }
    uintptr_t va, end;
    rc = uva_check(base, r.r_offset, sizeof(uint64_t), &va);
    if (!rc)
      rc = uva_check(base, r.r_offset + sizeof(uint64_t), 0, &end);
    if (rc) {
      pr_err("elf: relocation offset %llx outside the image\n",
             (unsigned long long)r.r_offset);
      return rc;
    }
    char *p = (char *)image_kptr(c, va);
    if (!p) {
      pr_err("elf: relocation target %p is not mapped\n", (void *)va);
      return MOOSK_ENOEXEC;
    }
    uint64_t val = base + (uint64_t)r.r_addend;
    memcpy(p, &val, sizeof(val));
  }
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
  /* load_base is added to every image VA (0 = the image's own addresses);
   * win_base is where the image's stack/mmap offsets are measured from */
  uintptr_t load_base = 0, win_base = task_uva_base();
  uint64_t seg_align = 0; /* largest PT_LOAD p_align: the base must honour it */

  rc = rd(&f, &eh, sizeof(eh), 0);
  if (!rc)
    rc = elf_check(&eh);
  if (rc)
    goto out;

  /* read all phdrs once, then size the page cache to the actual
   * footprint: distinct pages <= sum of PT_LOAD pages + stack pages.
   * Beyond LPAGE_MAX the load fails LOUDLY here (a fixed-size cache
   * that silently stopped caching used to fail later with a confusing
   * EEXIST on the first revisited page — round-1 finding F4). */
  for (unsigned i = 0; i < eh.e_phnum && !rc; i++)
    rc = rd(&f, &phs[i], sizeof(phs[i]),
            eh.e_phoff + (uint64_t)i * eh.e_phentsize);
  if (rc)
    goto out;
  rc = elf_check_pie(&eh, phs);
  if (!rc)
    rc = elf_check_align(phs, eh.e_phnum);
  if (!rc)
    rc = elf_check_overlap(phs, eh.e_phnum);
  if (rc)
    goto out;

  as = hal::aspace_create();
  if (!as) {
    rc = MOOSK_ENOMEM;
    goto out;
  }

  win_base = hal::user_pages->reserve_base(as);
  if (!win_base)
    win_base = task_uva_base(); /* 0 = the platform's static window */
  /* TRIPWIRE (permanent): the platform owes us a placement base aligned to
   * every segment and to its own page size, with a layout that fits the
   * window it advertised (the window check is a security boundary). */
  seg_align = hal::page_size;
  for (unsigned i = 0; i < eh.e_phnum; i++)
    if (phs[i].p_type == PT_LOAD && phs[i].p_align > seg_align)
      seg_align = phs[i].p_align;
  if ((win_base & (seg_align - 1)) ||
      win_base + task_mmap_offset() + task_mmap_max() > task_uva_top())
    panic("elf: load base %p (align %llx) does not fit the user window "
          "[%p,%p)\n",
          (void *)win_base, (unsigned long long)seg_align,
          (void *)task_uva_base(), (void *)task_uva_top());
  load_base = win_base;
  pr_dbg("ld: '%v' ET_DYN base %p entry %p\n", absref.arg(), (void *)win_base,
         (void *)(load_base + eh.e_entry));
  total = task_ustack_pages();
  for (unsigned i = 0; i < eh.e_phnum && !rc; i++) {
    if (phs[i].p_type != PT_LOAD)
      continue;
    size_t np;
    rc = phdr_pages(load_base, &phs[i], &np);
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
      rc = load_segment(&f, as, &cache, &phs[i], load_base);
  if (rc)
    goto fail;

  /* The image is in place, but its data pointers still hold link-time
   * addresses: relocate and only then hand out the final permissions (the
   * loader writes through the pages' kernel alias, so this also works for
   * a textrel in a read-only segment). */
  for (unsigned i = 0; i < eh.e_phnum && !rc; i++)
    if (phs[i].p_type == PT_DYNAMIC)
      rc = relocate(&cache, &phs[i], load_base);
  if (rc)
    goto fail;
  for (unsigned i = 0; i < cache.e.size(); i++) {
    rc = hal::user_pages->protect(as, cache.e[i].va, cache.e[i].prot);
    if (rc)
      goto fail;
  }

  uintptr_t top;
  size_t npages;
  void *pas[USTACK_PAS_MAX];
  uintptr_t sp;
  int narg;
  struct task *t;

  top = win_base + task_ustack_offset();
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

  t = task_create_user(argv[0], as, load_base + eh.e_entry, sp, narg, sp + 8,
                       true, dup_fd, dup_file);
  if (!t) {
    rc = MOOSK_ENOMEM; /* task or stack allocation failed */
    goto fail;
  }
  t->uva_base = win_base; /* the layout offsets are relative to this */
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
