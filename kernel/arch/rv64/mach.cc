#include <stdint.h>

#include "dtb.hh"
#include "hal_arch.hh"
#include "../../hal.hh"
#include "mm.hh"
#include "moosk/alloc.hh"
#include "printk.hh"
#include "smp.hh"
#include "trapframe.hh"
#include "util.hh"

namespace moos {
namespace hal {

/* QEMU riscv64 virt defaults, overridden by dtb when present */
static uintptr_t plic_base = 0x0c000000;
static uint32_t timebase_hz = 10000000;
/* QEMU virt PCIe ECAM (config space window); present on every rv64 virt
 * machine, mapped 1:1 below so PCI drivers can scan it */
#define PCIE_ECAM_BASE 0x4010000000UL

/* ---- Sv39 MMU: 1:1 map of low MMIO + RAM ---- */
#define PTE_V (1UL << 0)
#define PTE_R (1UL << 1)
#define PTE_W (1UL << 2)
#define PTE_X (1UL << 3)
#define PTE_U (1UL << 4)
#define PTE_A (1UL << 6)
#define PTE_D (1UL << 7)
#define PTE_G (1UL << 5) /* global: survives sfence.vma and ASID switches */
#define PTE_LEAF (PTE_V | PTE_R | PTE_W | PTE_X | PTE_A | PTE_D)
/* kernel-map leaves (MMIO + RAM) are shared into every user aspace, so
 * they must be GLOBAL: with per-aspace ASIDs the context switch needs no
 * sfence.vma, and only global entries survive it */
#define PTE_LEAF_G (PTE_LEAF | PTE_G)

/* per-task user VA window (root[1]): code, stack, mmap */
#define UAREA_BASE 0x40000000UL
#define UAREA_SIZE 0x40000000UL

static uint64_t l2pt[512] __attribute__((aligned(4096)));
static uint64_t l1pt[512] __attribute__((aligned(4096)));
/* low 1 GiB MMIO window, 2 MiB leaves, except the first 2 MiB which is
 * 4 KiB pages. Entry 0 of the 4 KiB table is deliberately left invalid:
 * VA 0 must never be mapped, or a NULL deref reads whatever is at
 * physical 0 instead of faulting. The carve-out is one PAGE, not one
 * block, because QEMU virt's poweroff/reboot "test" device sits at
 * 0x100000 — inside the first 2 MiB. */
static uint64_t l1dev[512] __attribute__((aligned(4096)));
static uint64_t l0dev[512] __attribute__((aligned(4096)));

void mmu_init(uintptr_t ram_base, unsigned long ram_size) {
  /* root entry 0: low MMIO (test, plic, uart, virtio) as 2 MiB leaves,
   * with the first 2 MiB as 4 KiB pages whose entry 0 is left invalid so
   * a NULL deref faults (see l1dev/l0dev) */
  l2pt[0] = ((uintptr_t)l1dev >> 2) | PTE_V;
  l1dev[0] = ((uintptr_t)l0dev >> 2) | PTE_V;
  for (unsigned long i = 1; i < 512; i++)
    l0dev[i] = ((i << 12) >> 2) | PTE_LEAF_G;
  for (unsigned long i = 1; i < 512; i++)
    l1dev[i] = ((i << 21) >> 2) | PTE_LEAF_G;
  /* PCIe ECAM 1 GiB leaf: without it any PCI config-space access (e.g. the
   * bochs-display scan) takes a load page fault on a real machine region */
  l2pt[PCIE_ECAM_BASE >> 30] = PTE_LEAF_G;
  /* root entry for RAM -> level-1 table, 2 MiB leaves, 1:1.
   * leaf/table PTEs carry the PPN at bit 10: pa >> 2 */
  l2pt[ram_base >> 30] = ((uintptr_t)l1pt >> 2) | PTE_V;
  for (unsigned long i = 0; i < ((ram_size + (2UL << 20) - 1) >> 21); i++)
    l1pt[i] = ((ram_base + (i << 21)) >> 2) | PTE_LEAF_G;

  hal_csr_write(satp, (8UL << 60) | ((uintptr_t)l2pt >> 12));
  __asm__ volatile("sfence.vma zero, zero" ::: "memory");
  printk("moosk: mmu: sv39, 1:1 enabled\n");
}

/* ---- per-task Sv39 spaces ----
 * root[0] (low MMIO table) and root[2] (kernel RAM l1pt) are shared with
 * the kernel map (S-mode only, global leaves); root[1] is the per-task
 * user window under this space's ASID. */
struct rv64_as {
  uint64_t *root;
  uint64_t *l1;
  uint64_t asid; /* satp ASID field; 0 is the kernel map */
};

/* ASID allocator: 16 bits (satp 44..59). ASID 0 is the kernel map.
 * aspace_create runs under the BKL (kernel code is serialized on SMP),
 * so a plain counter is fine. On wrap, one full sfence.vma invalidates
 * every non-global entry, making all ASIDs safe to reuse. */
static uint64_t next_asid = 1;
#define ASID_MAX (1UL << 16)

/* full satp word for a space (NULL = kernel map, ASID 0) */
static uint64_t satp_of(const struct rv64_as *as) {
  uintptr_t root = as ? (uintptr_t)as->root : (uintptr_t)l2pt;
  uint64_t asid = as ? as->asid : 0;
  return (8UL << 60) | (asid << 44) | (root >> 12);
}

static uint64_t *pt_alloc(void) {
  uint64_t *p = (uint64_t *)mm_page_alloc();
  if (p)
    memset(p, 0, 4096);
  return p;
}

void *aspace_create(void) {
  struct rv64_as *as = (struct rv64_as *)calloc(1, sizeof(*as));
  if (!as)
    return NULL;
  as->root = pt_alloc();
  as->l1 = pt_alloc();
  if (!as->root || !as->l1) {
    if (as->root)
      mm_page_free(as->root);
    if (as->l1)
      mm_page_free(as->l1);
    mm_free(as);
    return NULL;
  }
  as->root[0] = l2pt[0]; /* shared low-MMIO leaf, S-mode */
  as->root[2] = l2pt[2]; /* shared kernel RAM table, S-mode */
  as->root[1] = ((uintptr_t)as->l1 >> 2) | PTE_V;
  if (next_asid >= ASID_MAX) { /* wrap: flush all non-global entries */
    __asm__ volatile("sfence.vma zero, zero" ::: "memory");
    next_asid = 1;
  }
  as->asid = next_asid++;
  return as;
}

/* map one 4 KiB user page (U RWX) at va */
int aspace_map(void *h, uintptr_t va, uintptr_t pa, unsigned prot) {
  struct rv64_as *as = (struct rv64_as *)h;
  int rc = mmu_prot_valid(prot);
  if (rc)
    return rc;
  if (!as || va < UAREA_BASE || va >= UAREA_BASE + UAREA_SIZE)
    return MOOSK_EINVAL;
  if ((va | pa) & 0xfff)
    return MOOSK_EINVAL;

  unsigned l1i = (va >> 21) & 0x1ff;
  unsigned l0i = (va >> 12) & 0x1ff;
  uint64_t e = as->l1[l1i];
  uint64_t *l0;
  if (!(e & PTE_V)) {
    l0 = pt_alloc();
    if (!l0)
      return MOOSK_ENOMEM;
    as->l1[l1i] = ((uintptr_t)l0 >> 2) | PTE_V;
  } else {
    if (e & (PTE_R | PTE_W | PTE_X))
      return MOOSK_EEXIST;
    l0 = (uint64_t *)((e >> 10) << 12);
  }
  if (l0[l0i] & PTE_V)
    return MOOSK_EEXIST;
  uint64_t pte = PTE_V | PTE_A | PTE_D;
  if (prot & MMU_PROT_R)
    pte |= PTE_R;
  if (prot & MMU_PROT_W)
    pte |= PTE_W;
  if (prot & MMU_PROT_X)
    pte |= PTE_X;
  if (prot & MMU_PROT_USER)
    pte |= PTE_U;
  l0[l0i] = (pa >> 2) | pte;
  __asm__ volatile("sfence.vma %0, zero" : : "r"(va) : "memory");
  return 0;
}

/* unmap one 4 KiB user page; *pa_out (optional) receives the physical
 * page so the caller can free it (partial-mmap rollback) */
int aspace_unmap(void *h, uintptr_t va, uintptr_t *pa_out) {
  struct rv64_as *as = (struct rv64_as *)h;
  if (!as || va < UAREA_BASE || va >= UAREA_BASE + UAREA_SIZE || (va & 0xfff))
    return MOOSK_EINVAL;
  unsigned l1i = (va >> 21) & 0x1ff;
  unsigned l0i = (va >> 12) & 0x1ff;
  uint64_t e = as->l1[l1i];
  if (!(e & PTE_V) || (e & (PTE_R | PTE_W | PTE_X)))
    return MOOSK_ENOENT; /* no level-0 table here */
  uint64_t *l0 = (uint64_t *)((e >> 10) << 12);
  uint64_t pte = l0[l0i];
  if (!(pte & PTE_V))
    return MOOSK_ENOENT;
  l0[l0i] = 0;
  if (pa_out)
    *pa_out = (pte >> 10) << 12;
  __asm__ volatile("sfence.vma %0, zero" : : "r"(va) : "memory");
  return 0;
}

/* change permissions of kernel 1:1 RAM leaves (2 MiB granularity) */
int mmu_kprotect(uintptr_t pa, size_t len, unsigned prot) {
  if (mmu_prot_valid(prot) || (pa | len) & ((2UL << 20) - 1))
    return MOOSK_EINVAL;
  for (uintptr_t a = pa; a < pa + len; a += 2UL << 20) {
    uint64_t *e = &l1pt[(a >> 21) & 0x1ff];
    if (!(*e & PTE_V) || !(*e & (PTE_R | PTE_W | PTE_X)))
      return MOOSK_EINVAL; /* not a RAM leaf */
    uint64_t pte = PTE_V | PTE_A | PTE_D;
    if (prot & MMU_PROT_R)
      pte |= PTE_R;
    if (prot & MMU_PROT_W)
      pte |= PTE_W;
    if (prot & MMU_PROT_X)
      pte |= PTE_X;
    *e = (a >> 2) | pte;
  }
  __asm__ volatile("sfence.vma zero, zero" ::: "memory");
  return 0;
}

void aspace_switch(void *h) {
  /* No sfence.vma here: kernel leaves are global (PTE_G) and every user
   * space has its own ASID, so switching needs no invalidation. ASID
   * reuse after a wrap is flushed once in aspace_create. */
  hal_csr_write(satp, satp_of((struct rv64_as *)h));
}

/* value task_switch loads into satp: the FULL satp word (MODE|ASID|root),
 * not just the root pointer — switch.S does csrw satp, a2 */
uintptr_t aspace_root(void *h) {
  return satp_of((struct rv64_as *)h);
}

/* free user data pages (U leaves), level-0 tables, then the space */
void aspace_destroy(void *h) {
  struct rv64_as *as = (struct rv64_as *)h;
  if (!as)
    return;
  for (unsigned l1i = 0; l1i < 512; l1i++) {
    uint64_t e = as->l1[l1i];
    if (!(e & PTE_V) || (e & (PTE_R | PTE_W | PTE_X)))
      continue;
    uint64_t *l0 = (uint64_t *)((e >> 10) << 12);
    for (unsigned l0i = 0; l0i < 512; l0i++)
      if ((l0[l0i] & PTE_V) && (l0[l0i] & PTE_U))
        mm_page_free((void *)((l0[l0i] >> 10) << 12));
    mm_page_free(l0);
  }
  mm_page_free(as->l1);
  mm_page_free(as->root);
  mm_free(as);
}

/* first entry to U-mode: frame built by the loader, never returns */
void user_ret(struct trapframe *tf); /* trap_entry.S */

void user_tf_init(struct trapframe *tf, uintptr_t entry, uintptr_t sp,
                  unsigned long a0, unsigned long a1) {
  memset(tf, 0, sizeof(*tf));
  tf->regs[1] = sp;  /* x2 */
  tf->regs[9] = a0;  /* x10 = argc */
  tf->regs[10] = a1; /* x11 = argv */
  tf->sepc = entry;
  /* SPIE: irqs on after sret; SPP=0 -> U-mode. SUM must be set too:
   * user_ret loads this into sstatus, and the S-mode trap handler
   * builds its trapframe on the USER stack — without SUM every store
   * to a U-page faults in trap_entry's prologue (fault loop). */
  /* FS=Initial: user FP enabled (mstatus.FS is on kernel-wide too, see
   * init()); trap frames carry f0-f31+fcsr */
  tf->sstatus = SSTATUS_SPIE | SSTATUS_SUM | SSTATUS_FS_INITIAL;
}

void init(void) {
  const struct dtb_node *root = dtb_root();
  if (root) {
    const struct dtb_node *n = dtb_find_compatible(root, "riscv,plic0");
    if (n) {
      const struct dtb_prop *reg = dtb_get_prop(n, "reg");
      if (reg)
        plic_base = (uintptr_t)dtb_prop_u64(reg, 0);
    }
    const struct dtb_node *cpus = dtb_get_child(root, "cpus");
    if (cpus) {
      const struct dtb_prop *tb = dtb_get_prop(cpus, "timebase-frequency");
      if (tb)
        timebase_hz = dtb_prop_u32(tb, 0);
    }
  }
  /* OpenSBI leaves the S-mode context threshold at 7 (disabled);
   * re-enable it or no PLIC irq ever reaches us. Per-hart: PLIC
   * contexts are 2 per hart (M-mode then S-mode), so hart H's S-mode
   * context is 2*H+1 — the boot hart is not necessarily hart 0
   * (QEMU -smp 2 boots on hart 1). Context regs (threshold/claim)
   * stride 0x1000 from 0x200000, enables stride 0x80 from 0x2000. */
  unsigned ctx = 2u * this_cpu()->hartid + 1u;
  hal_write32(plic_base + 0x200000 + (uintptr_t)ctx * 0x1000, 0);
  /* SUM: syscall handlers run in S-mode but touch user pages (write
   * buffers, trap frames on the user stack) */
  hal_csr_set(sstatus, SSTATUS_SUM);
  /* FS=Initial: enable the F/D extension in S-mode. Without this every
   * FP insn (incl. the fsd/fld in task_switch/trap_entry) faults. The
   * hardware marks FS Dirty on first FP use. */
  hal_csr_clear(sstatus, SSTATUS_FS_MASK);
  hal_csr_set(sstatus, SSTATUS_FS_INITIAL);
  hal_csr_write(stvec, (unsigned long)trap_entry);
}

void irqs_enable(void) {
  /* no STIE yet: mtimecmp is pending at boot; M3 wires SBI set_timer */
  hal_csr_set(sie, SIE_SEIE | SIE_SSIE);
  hal_csr_set(sstatus, SSTATUS_SIE);
}

/* PLIC: THIS hart's S-mode context number (2 contexts per hart:
 * M-mode then S-mode). Threshold/claim regs stride 0x1000 from
 * 0x200000, enables stride 0x80 from 0x2000. */
static unsigned plic_sctx(void) { return 2u * this_cpu()->hartid + 1u; }

void irq_enable(uint32_t irq) {
  uintptr_t plic = plic_base;
  hal_write32(plic + (uintptr_t)irq * 4, 1); /* priority */
  uintptr_t en =
      plic + 0x2000 + (uintptr_t)plic_sctx() * 0x80 + ((uintptr_t)irq / 32) * 4;
  hal_write32(en, hal_read32(en) | (1u << (irq % 32)));
}

uint32_t irq_claim(void) {
  return hal_read32(plic_base + 0x200000 + (uintptr_t)plic_sctx() * 0x1000 + 4);
}

void irq_complete(uint32_t irq) {
  if (irq)
    hal_write32(plic_base + 0x200000 + (uintptr_t)plic_sctx() * 0x1000 + 4,
                irq);
}

/* riscv dtb interrupts: single u32 cell */
uint32_t irq_parse(const struct dtb_prop *p) { return dtb_prop_u32(p, 0); }

uint64_t timer_now(void) {
  /* CLINT mtime MMIO is M-mode-only under OpenSBI PMP; read the S-mode
   * time CSR (OpenSBI sets mcounteren so rdtime does not trap). */
  return hal_csr_read(time);
}

uint32_t timer_freq(void) { return timebase_hz; }

/* SBI ecalls return {error, value} in a0/a1 and clobber a1-a5/t0-t6 —
 * the clobber list is LOAD-BEARING: a missing register here lets the
 * compiler keep a live value in it across the ecall, and OpenSBI's
 * M-mode handler trashes it. A saved sscratch landing in t6 made the
 * restore write OpenSBI's garbage into sscratch (the -smp wedges: the
 * next trap entry then runs on a per-cpu pointer into the user space).
 * OpenSBI's handler also CLOBBERS tp and resets sscratch (both hold
 * &cpus[cpu] on this hart), so save/restore them around the call. */
/* a2 is NOT here: it is a "+r" operand pinned to the a2 register (see
 * sbi_ecall) — a register cannot be both an operand and a clobber. */
#define SBI_ECALL_CLOBBERS                                                     \
  "memory", "a3", "a4", "a5", "t0", "t1", "t2", "t3", "t4", "t5", "t6"

static long sbi_ecall(long a0, long a1, long a2, long a6, long a7) {
  unsigned long tp_save, ss_save;
  __asm__ volatile("mv %0, tp" : "=r"(tp_save));
  __asm__ volatile("csrr %0, sscratch" : "=r"(ss_save));
  register long r0 __asm__("a0") = a0;
  register long r1 __asm__("a1") = a1;
  /* a2 MUST be pinned to the a2 register: it is an SBI argument (e.g.
   * the HSM hart_start opaque = the cpu index). A plain "r"(a2) input
   * lets the compiler pick any register, so the secondary hart got a
   * garbage opaque and indexed cpus[] with it (two harts sharing one
   * per_cpu struct). It is "+r" (read-write) because OpenSBI clobbers
   * a2-a5, so it cannot also appear in the clobber list. */
  register long r2 __asm__("a2") = a2;
  register long r6 __asm__("a6") = a6;
  register long r7 __asm__("a7") = a7;
  /* IRQS OFF around the whole sequence: OpenSBI leaves tp/sscratch
   * clobbered until our restore below — an interrupt arriving in that
   * window would enter the trap handler with tp = garbage. */
  const unsigned long ie = hal_irq_save();
  __asm__ volatile("ecall"
                   : "+r"(r0), "+r"(r1), "+r"(r2), "+r"(r6), "+r"(r7)
                   :
                   : SBI_ECALL_CLOBBERS);
  __asm__ volatile("mv tp, %0\n\tcsrw sscratch, %1"
                   :
                   : "r"(tp_save), "r"(ss_save)
                   : "memory");
  hal_irq_restore(ie);
  return r0;
}

/* SBI set_timer: schedule a supervisor timer irq delta timebase units
 * from now. Takes ABSOLUTE time (Linux does now + delta too). TIME
 * extension first, legacy ecall fallback. Per-hart: arms OUR mtimecmp. */
void timer_arm(uint64_t delta) {
  long when = (long)(hal_csr_read(time) + delta);
  long rc = sbi_ecall(when, 0, 0, 0, 0x54494D45); /* "TIME" ext, fid 0 */
  if (rc < 0)
    sbi_ecall(when, 0, 0, 0, 0); /* legacy set_timer (ext 0, fid 0) */
}

void timer_irq_enable(void) {
  /* pending boot STIP clears once the first set_timer re-arms mtimecmp */
  hal_csr_set(sie, SIE_STIE);
}

/* QEMU virt sifive test device: 0x5555 = clean exit */
void poweroff(void) {
  hal_write32(0x100000, 0x5555);
  for (;;)
    hal_idle();
}

/* ---- SMP ---- */

extern "C" void smp_secondary_entry(void); /* percpu.S */

/* SBI HSM hart_start(hartid, entry, opaque): ext 0x48534D "HSM", fid 0.
 * a0 = hartid, a1 = entry, a2 = opaque; the hart enters `entry` in
 * S-mode with a0 = hartid, a1 = opaque. The boot hart may be ANY hart
 * (QEMU -smp 2 boots on hart 1), so cpus[] indices are hart-independent:
 * the boot hart is cpu 0 and secondaries get their index as opaque. */
void mach_smp_boot_secondaries(unsigned ncpus) {
  for (unsigned c = 1; c < ncpus; c++) {
    long rc = sbi_ecall((long)smp_cpu_hart(c), (long)smp_secondary_entry,
                        (long)c, 0, 0x48534D);
    /* a hart that fails to start is a silent SMP regression (the cpu
     * never comes online and its share of the ready queue never runs):
     * say so loudly instead of booting "successfully" on fewer cpus */
    if (rc < 0)
      pr_err("moosk: cpu %u (hart %u): HSM hart_start failed: %ld\n", c,
             smp_cpu_hart(c), rc);
  }
}

/* reschedule IPI: SBI sPI extension send_ipi (ext 0x735049 "sPI", fid 0):
 * a0 = hart_mask_base, a1 = hart_mask (bits relative to the base).
 * (The legacy ext-4 send_ipi takes a POINTER to the mask in a0 — passing
 * a mask value faults in M-mode.) The target traps with SSIP
 * (scause 1) -> sched_ipi(). */
void mach_ipi_resched(unsigned cpu) {
  sbi_ecall(0, (long)(1UL << smp_cpu_hart(cpu)), 0, 0, 0x735049);
}

} /* namespace hal */
} /* namespace moos */
