#include <stdint.h>

#include "dtb.hh"
#include "hal_arch.hh"
#include "../../hal.hh"
#include "mm.hh"
#include "moosk/alloc.hh"
#include "printk.hh"
#include "sched.hh"
#include "smp.hh"
#include "trap.hh"
#include "trapframe.hh"
#include "util.hh"

/* QEMU aarch64 virt defaults (GICv3), overridden by dtb when present */
static uintptr_t gicd_base = 0x08000000;
static uintptr_t gicr_base = 0x080a0000;

/* valid kernel-sp range for the trap-entry guard (set by mmu_init);
 * asm-visible, do not rename without updating trap_entry.S */
uintptr_t kva_lo;
uintptr_t kva_hi;

namespace moos {
namespace hal {

/* ---- stage-1 MMU: 4 KiB granule, 48-bit VA, 1:1 ---- */
#define MMU_ATTR_DEVICE 0x04UL /* MAIR attr0: device-nGnRE */
#define MMU_ATTR_NORMAL 0xFFUL /* MAIR attr1: normal WBWA */
#define MMU_AF (1UL << 10)     /* access flag (must be set) */
#define MMU_SH (3UL << 8)      /* shareable: inner (must match TCR.SH0) */
#define MMU_DESC_VALID 0x1UL
#define MMU_DESC_TABLE 0x3UL
#define MMU_AP_USER (1UL << 6)           /* AP[1]: EL0 access */
#define MMU_AP_RO (1UL << 7)             /* AP[2]: read-only */
#define MMU_PXN (1UL << 53)              /* privileged execute-never */
#define MMU_UXN (1UL << 54)              /* user execute-never */
#define MMU_PA_MASK 0x0000FFFFFFFFF000UL /* leaf PA field: bits [47:12] */

static uint64_t l0pt[512] __attribute__((aligned(4096)));
static uint64_t l1pt[512] __attribute__((aligned(4096)));
static uint64_t l2pt[512] __attribute__((aligned(4096)));
/* low 1 GiB device window, 2 MiB blocks, except the first 2 MiB which is
 * 4 KiB pages. Entry 0 of the 4 KiB table is deliberately left invalid:
 * VA 0 must not be mapped, or a NULL deref silently reads device space
 * instead of faulting (the `crash` command returned normally on arm64 for
 * exactly this reason). The carve-out is one PAGE, not one block: on rv64
 * QEMU's poweroff device sits at 0x100000, inside the first 2 MiB, and
 * unmapping the whole block broke it. */
static uint64_t l2dev[512] __attribute__((aligned(4096)));
static uint64_t l3dev[512] __attribute__((aligned(4096)));

/* per-task user VA window: inside l1[1]'s 1 GiB, past the kernel RAM
 * blocks (l2[0..63] are shared S-mode; user lives at l2[64..511]) */
#define UAREA_BASE 0x40000000UL
#define UAREA_SIZE 0x40000000UL

/* ---- per-task stage-1 spaces ----
 * task L0[0]->task L1; L1[0] device block shared; L1[1]->task L2 whose
 * first 64 entries are the kernel RAM blocks (S-mode); user maps get
 * level-3 tables in the 0x40000000..0x80000000 window.
 *
 * QEMU hvf on Apple silicon only walks the boot-time TTBR0 root: a
 * fresh, provably-valid chain under a later-written root still faults
 * exactly as if the boot root walked (verified via chain dumps and
 * AT S1E0R). Until that is understood, MOOSK_SHARED_ASPACE runs every
 * task inside the kernel tables: user mappings are installed into the
 * global l0pt/l1pt/l2pt. User/kernel isolation and page permissions
 * are unchanged; user-user isolation is lost on this target (open:
 * per-task TTBR0 roots on arm64 HVF — QEMU hvf only walks the boot
 * root, see above). */
#ifndef MOOSK_SHARED_ASPACE
#define MOOSK_SHARED_ASPACE 0
#endif

struct arm64_as {
  uint64_t *l0, *l1, *l2;
};

static uint64_t *pt_alloc(void) {
  uint64_t *p = (uint64_t *)mm_page_alloc();
  if (p)
    memset(p, 0, hal::page_size);
  return p;
}

/* Clean a page-table page to the point of coherency after writing it.
 * The PTW must observe table pages via its own path; keeping the
 * cleans after every table write is cheap, defensive hygiene (the
 * real Apple-hvf coherency issue was stale TLB non-leaf entries —
 * handled by the flush in task_switch). */
static void mmu_clean_page(const void *va) {
  uintptr_t a = (uintptr_t)va;
  for (unsigned o = 0; o < 4096; o += 64)
    __asm__ volatile("dc civac, %0" : : "r"(a + o) : "memory");
  __asm__ volatile("dsb sy" ::: "memory");
}

/* arch-agnostic prot flags (kernel/mmu.h) -> L3 leaf descriptor bits.
 * Encodings follow Linux arm64 (pgtable-prot.h): user text AP=11 with
 * PXN, user data AP=01 with UXN|PXN, kernel text AP=10 with UXN. */
static uint64_t leaf_bits(unsigned prot) {
  uint64_t e =
      (1UL << 2) /* attr1: normal */ | MMU_SH | MMU_AF | MMU_DESC_TABLE;
  if (prot & MMU_PROT_USER)
    e |= MMU_AP_USER;
  if (!(prot & MMU_PROT_W))
    e |= MMU_AP_RO;
  if (prot & MMU_PROT_X)
    e |= (prot & MMU_PROT_USER) ? MMU_PXN : MMU_UXN;
  else
    e |= MMU_PXN | MMU_UXN;
  return e;
}

void *aspace_create(void) {
  struct arm64_as *as = (struct arm64_as *)calloc(1, sizeof(*as));
  if (!as)
    return NULL;
#if MOOSK_SHARED_ASPACE
  as->l0 = l0pt;
  as->l1 = l1pt;
  as->l2 = l2pt;
  return as;
#else
  as->l0 = (uint64_t *)pt_alloc();
  as->l1 = (uint64_t *)pt_alloc();
  as->l2 = (uint64_t *)pt_alloc();
  if (!as->l0 || !as->l1 || !as->l2) {
    if (as->l0)
      mm_page_free(as->l0);
    if (as->l1)
      mm_page_free(as->l1);
    if (as->l2)
      mm_page_free(as->l2);
    mm_free(as);
    return NULL;
  }
  as->l0[0] = (uintptr_t)as->l1 | MMU_DESC_TABLE;
  as->l1[0] = l1pt[0]; /* shared low-device table (l2dev) */
  as->l1[0x4000000000UL >> 30] = l1pt[0x4000000000UL >> 30]; /* PCIe ECAM */
  as->l1[1] = (uintptr_t)as->l2 | MMU_DESC_TABLE;
  for (unsigned i = 0; i < 64; i++)
    if (l2pt[i] & MMU_DESC_VALID) /* copy kernel RAM blocks, S-mode */
      as->l2[i] = l2pt[i];
  mmu_clean_page(as->l0);
  mmu_clean_page(as->l1);
  mmu_clean_page(as->l2);
  return as;
#endif /* MOOSK_SHARED_ASPACE */
}

/* map one 4 KiB page at va */
int aspace_map(void *h, uintptr_t va, uintptr_t pa, unsigned prot) {
  struct arm64_as *as = (struct arm64_as *)h;
  int rc = mmu_prot_valid(prot);
  if (rc)
    return rc;
  if (!as || va < UAREA_BASE || va >= UAREA_BASE + UAREA_SIZE)
    return MOOSK_EINVAL;
  if ((va | pa) & 0xfff)
    return MOOSK_EINVAL;

  unsigned l2i = (va - UAREA_BASE) >> 21;
  uint64_t e = as->l2[l2i];
  uint64_t *l3;
  if (!(e & MMU_DESC_TABLE)) { /* fresh level-3 table */
    if (e & MMU_DESC_VALID)
      return MOOSK_EEXIST; /* S-mode block occupies this region */
    l3 = (uint64_t *)pt_alloc();
    if (!l3)
      return MOOSK_ENOMEM;
    as->l2[l2i] = (uintptr_t)l3 | MMU_DESC_TABLE;
    mmu_clean_page(as->l2);
  } else {
    l3 = (uint64_t *)(e & ~0xfffUL);
  }

  unsigned l3i = (va >> 12) & 0x1ff;
  if (l3[l3i] & MMU_DESC_VALID)
    return MOOSK_EEXIST;
  /* L3 page descriptors are type 0b11 (0b01 at L3 is a block descriptor,
   * invalid at this level for 4 KiB granules — verified on hvf + TCG) */
  l3[l3i] = pa | leaf_bits(prot);
  mmu_clean_page(l3);
  return 0;
}

/* unmap one 4 KiB user page; *pa_out (optional) receives the physical
 * page so the caller can free it (partial-mmap rollback) */
int aspace_unmap(void *h, uintptr_t va, uintptr_t *pa_out) {
  struct arm64_as *as = (struct arm64_as *)h;
  if (!as || va < UAREA_BASE || va >= UAREA_BASE + UAREA_SIZE || (va & 0xfff))
    return MOOSK_EINVAL;
  unsigned l2i = (va - UAREA_BASE) >> 21;
  uint64_t e = as->l2[l2i];
  if (!(e & MMU_DESC_TABLE))
    return MOOSK_ENOENT;
  uint64_t *l3 = (uint64_t *)(e & ~0xfffUL);
  unsigned l3i = (va >> 12) & 0x1ff;
  uint64_t pte = l3[l3i];
  if (!(pte & MMU_DESC_VALID))
    return MOOSK_ENOENT;
  l3[l3i] = 0;
  if (pa_out)
    *pa_out = pte & MMU_PA_MASK;
  mmu_clean_page(l3);
  __asm__ volatile("dsb ish; tlbi vmalle1; dsb ish; isb" ::: "memory");
  return 0;
}

/* change permissions of kernel 1:1 RAM blocks (2 MiB granularity in l2pt).
 * leaf_bits() computes the AP/PXN/UXN part; at L2 the descriptor type is
 * block (0b01), not table (0b11). */
int mmu_kprotect(uintptr_t pa, size_t len, unsigned prot) {
  if (mmu_prot_valid(prot) || (pa | len) & ((2UL << 20) - 1))
    return MOOSK_EINVAL;
  for (uintptr_t a = pa; a < pa + len; a += 2UL << 20) {
    uint64_t *e = &l2pt[(a >> 21) & 0x1ff];
    if (!(*e & MMU_DESC_VALID) || (*e & 0x2UL))
      return MOOSK_EINVAL; /* not a 2 MiB block */
    *e = (a & MMU_PA_MASK) | (leaf_bits(prot) & ~MMU_DESC_TABLE) |
         MMU_DESC_VALID;
  }
  mmu_clean_page(l2pt);
  __asm__ volatile("tlbi vmalle1\ndsb sy" ::: "memory");
  hal_fence_i();
  return 0;
}

void aspace_switch(void *h) {
  struct arm64_as *as = (struct arm64_as *)h;
  uintptr_t l0 = as ? (uintptr_t)as->l0 : (uintptr_t)l0pt;
  if ((uintptr_t)hal_sysreg_read(ttbr0_el1) == l0)
    return; /* same root: TLB entries stay valid */
  hal_sysreg_write(ttbr0_el1, l0);
  /* Apple hvf serves stale non-leaf TLB/walk-cache entries across a
   * TTBR0 change; the old root's tables may be freed right after this
   * (task exit), so the flush is mandatory, not hygiene */
  __asm__ volatile("isb; tlbi vmalle1; dsb ish; isb" ::: "memory");
}

/* root-table pointer for task_switch's inline aspace switch */
uintptr_t aspace_root(void *h) {
  struct arm64_as *as = (struct arm64_as *)h;
  return as ? (uintptr_t)as->l0 : (uintptr_t)l0pt;
}

/* free user data pages (EL0-accessible leaves), l3 tables, then space */
void aspace_destroy(void *h) {
  struct arm64_as *as = (struct arm64_as *)h;
  if (!as)
    return;
#if MOOSK_SHARED_ASPACE
  /* the space only borrows the GLOBAL kernel tables — never free them;
   * zero the user-area l2 slots instead, then flush the (shared) TLB:
   * stale user entries must not survive into the next task. */
  for (unsigned l2i = 64; l2i < 512; l2i++) { /* skip kernel RAM blocks */
    uint64_t e = as->l2[l2i];
    if ((e & 0x3) != MMU_DESC_TABLE)
      continue;
    uint64_t *l3 = (uint64_t *)(e & ~0xfffUL);
    for (unsigned l3i = 0; l3i < 512; l3i++)
      if ((l3[l3i] & MMU_DESC_VALID) && (l3[l3i] & MMU_AP_USER)) {
        mm_page_free((void *)(l3[l3i] & MMU_PA_MASK));
      }
    mm_page_free(l3);
    as->l2[l2i] = 0;
  }
  mmu_clean_page(as->l2);
  __asm__ volatile("dsb ish; tlbi vmalle1; dsb ish; isb");
  mm_free(as);
#else
  for (unsigned l2i = 64; l2i < 512; l2i++) { /* skip kernel RAM blocks */
    uint64_t e = as->l2[l2i];
    if ((e & 0x3) != MMU_DESC_TABLE)
      continue;
    uint64_t *l3 = (uint64_t *)(e & ~0xfffUL);
    for (unsigned l3i = 0; l3i < 512; l3i++)
      if ((l3[l3i] & MMU_DESC_VALID) && (l3[l3i] & MMU_AP_USER)) {
        mm_page_free((void *)(l3[l3i] & MMU_PA_MASK));
      }
    mm_page_free(l3);
  }
  mm_page_free(as->l2);
  mm_page_free(as->l1);
  mm_page_free(as->l0);
  mm_free(as);
#endif /* MOOSK_SHARED_ASPACE */
}

void user_ret(struct trapframe *tf); /* trap_entry.S */

void user_tf_init(struct trapframe *tf, uintptr_t entry, uintptr_t sp,
                  unsigned long a0, unsigned long a1) {
  memset(tf, 0, sizeof(*tf));
  tf->regs[31] = sp; /* saved-sp slot: RESTORE_REGS loads it into SP_EL0
                      * for an EL0 return (see trap_entry.S) */
  tf->regs[0] = a0;  /* argc */
  tf->regs[1] = a1;  /* argv */
  tf->elr = entry;
  tf->spsr = 0; /* EL0t, daif unmasked */
}

void mmu_init(uintptr_t ram_base, unsigned long ram_size) {
  /* valid kernel-sp range for the trap-entry guard: all kernel
   * stacks (task heap blocks, boot stack) live inside the 1:1 RAM
   * map; a trapping sp outside it is corruption -> panic */
  kva_lo = ram_base;
  kva_hi = ram_base + ram_size;
  /* device attr 0, normal cacheable attr 1 */
  hal_sysreg_write(mair_el1, MMU_ATTR_DEVICE | (MMU_ATTR_NORMAL << 8));
  /* IPS=40-bit PA, EPD1 (no TTBR1 walks), TG0=4 KiB, T0SZ=16 (48-bit VA).
   * PTW memory attrs must match the tables' cacheability (WBWA normal,
   * attr1) — with IRGN0/ORGN0=NC the hardware walker reads DRAM directly
   * and misses freshly written, still-dirty table lines (hvf/Apple). */
  hal_sysreg_write(tcr_el1, (5UL << 32) /* IPS=40-bit PA */ | (1UL << 23) |
                                (1UL << 8)    /* IRGN0 */
                                | (1UL << 10) /* ORGN0 */
                                | (3UL << 12) /* SH0: inner */
                                | 16UL);
  __asm__ volatile("tlbi vmalle1");
  hal_fence_i();

  l0pt[0] = (uintptr_t)l1pt | MMU_DESC_TABLE;
  /* low 1 GiB device window as 2 MiB blocks, with the first 2 MiB as
   * 4 KiB pages whose entry 0 is left invalid so a NULL deref faults
   * (see l2dev/l3dev) */
  l1pt[0] = (uintptr_t)l2dev | MMU_DESC_TABLE;
  l2dev[0] = (uintptr_t)l3dev | MMU_DESC_TABLE;
  for (unsigned long i = 1; i < 512; i++)
    l3dev[i] = (i << 12) | (0UL << 2) | MMU_AF | MMU_DESC_VALID;
  for (unsigned long i = 1; i < 512; i++)
    l2dev[i] = (i << 21) | (0UL << 2) | MMU_AF | MMU_DESC_VALID;
  /* 1 GiB device block at 0x4000000000: PCIe ECAM (0x4010000000) */
  l1pt[0x4000000000UL >> 30] =
      (0x4000000000UL) | (0UL << 2) | MMU_AF | MMU_DESC_VALID;
  l1pt[ram_base >> 30] = (uintptr_t)l2pt | MMU_DESC_TABLE;
  for (unsigned long i = 0; i < ((ram_size + (2UL << 20) - 1) >> 21); i++)
    l2pt[i] =
        (ram_base + (i << 21)) | (1UL << 2) | MMU_SH | MMU_AF | MMU_DESC_VALID;
  mmu_clean_page(l0pt);
  mmu_clean_page(l1pt);
  mmu_clean_page(l2pt);
  mmu_clean_page(l2dev);
  mmu_clean_page(l3dev);

  hal_sysreg_write(ttbr0_el1, (uintptr_t)l0pt);
  hal_fence_i();
  /* M + C (data cache) + I (i-cache): exclusives need... debug */
  hal_sysreg_write(sctlr_el1,
                   hal_sysreg_read(sctlr_el1) | (1UL << 2) | (1UL << 12) | 1UL);
  hal_fence_i();
  printk("moosk: mmu: stage-1, 1:1 enabled\n");
}

/* Secondary cpus: PSCI CPU_ON starts a hart with MMU and caches OFF.
 * Re-apply the same per-cpu translation registers (the tables are
 * global and already built by the boot cpu). Without this, spinlocks
 * (exclusive monitors) run on Device-nGnRnE memory and never make
 * progress. */
void mmu_secondary_init(void) {
  hal_sysreg_write(mair_el1, MMU_ATTR_DEVICE | (MMU_ATTR_NORMAL << 8));
  hal_sysreg_write(tcr_el1, (5UL << 32) | (1UL << 23) | (1UL << 8) |
                                (1UL << 10) | (3UL << 12) | 16UL);
  hal_sysreg_write(ttbr0_el1, (uintptr_t)l0pt);
  hal_fence_i();
  hal_sysreg_write(sctlr_el1,
                   hal_sysreg_read(sctlr_el1) | (1UL << 2) | (1UL << 12) | 1UL);
  hal_fence_i();
}

/* GICv3 distributor + redistributor register offsets */
#define GICD_CTLR 0x000
#define GICD_IGROUPR 0x080
#define GICD_ISENABLER 0x100

/* GICv3 redistributor frames: 2 x 64 KiB per cpu, contiguous from
 * gicr_base (QEMU virt). Each hart must wake ITS OWN redistributor and
 * enable its PPIs/SGIs there — the old code always used cpu 0's frame,
 * so a secondary never saw its timer PPI or the reschedule SGI. */
#define GICR_STRIDE 0x20000UL
#define GICR_WAKER 0x14
#define GICR_WAKER_CHILDREN_ASLEEP (1u << 2)
#define GICR_SGI_OFFSET 0x10000
#define GICR_IGROUPR0 0x80
#define GICR_ISENABLER0 0x100

/* GICD_CTLR fields (QEMU hw/intc/gicv3_internal.h) */
#define GICD_CTLR_EN_GRP1 (1u << 1)
#define GICD_CTLR_RWP (1u << 31)

/* EL1 physical timer PPI (intid 30) */
#define IRQ_TIMER_PPI 30
/* reschedule IPI: SGI 1. NOT SGI 0: the shared trap API uses irq 0 to
 * mean "no interrupt" (irq_claim returns 0 for a spurious claim and
 * irq_complete(0) skips the EOI), so claiming intid 0 would leave the
 * SGI permanently ACTIVE — the CPU interface's running priority then
 * stays at 0 and every interrupt on that hart is blocked forever. */
#define IRQ_RESCHED_SGI 1

/* this hart's redistributor RD_base */
static uintptr_t gicr_self(void) {
  return gicr_base + GICR_STRIDE * (uintptr_t)this_cpu()->id;
}

void init(void) {
  const struct dtb_node *root = dtb_root();
  if (root) {
    const struct dtb_node *n = dtb_find_compatible(root, "arm,gic-v3");
    if (n) {
      const struct dtb_prop *reg = dtb_get_prop(n, "reg");
      if (reg) {
        /* reg = <gicd_base size gicr_base size ...>, 2+2 cells */
        gicd_base = (uintptr_t)dtb_prop_u64(reg, 0);
        gicr_base = (uintptr_t)dtb_prop_u64(reg, 2);
      }
    }
  }

  /* clear SCTLR.A: allow unaligned accesses (compiler merges the
     byte-wise 9p writers into single word stores at tbuf+7 etc.) */
  hal_sysreg_write(sctlr_el1, hal_sysreg_read(sctlr_el1) & ~(1u << 1));
  hal_fence_i();

  hal_sysreg_write(vbar_el1, trap_vectors);
  hal_fence_i();

  /* FP/SIMD enabled kernel-wide (CPACR_EL1.FPEN = 0b11): the kernel is
     now built with -march=armv8-a+fp and task_switch/trap_entry save and
     restore q0-q31+fpcr/fpsr (see trapframe.hh). */
  hal_sysreg_write(cpacr_el1, 3u << 20);
  hal_fence_i();

  /* wake THIS hart's redistributor (per-cpu: secondaries run init()
   * too, and a sleeping redistributor never delivers PPIs/SGIs) */
  hal_write32(gicr_self() + GICR_WAKER, 0);
  /* hw handshake poll: the redistributor clears ChildrenAsleep in bounded
   * time (init only, irqs off) — a real wait does not exist this early */
  while (hal_read32(gicr_self() + GICR_WAKER) & GICR_WAKER_CHILDREN_ASLEEP)
    ;

  /* system register access + group 1 enable */
  hal_sysreg_write(icc_sre_el1, 0x7);
  hal_sysreg_write(icc_pmr_el1, 0xff);
  hal_sysreg_write(icc_igrpen1_el1, 1);

  /* the distributor is GLOBAL: only the boot cpu programs it (a
   * secondary rewriting GICD_CTLR would clear the group enables) */
  if (this_cpu()->id == 0) {
    hal_write32(gicd_base + GICD_CTLR, GICD_CTLR_EN_GRP1);
    /* hw handshake poll: RWP clears once the distributor drains (bounded,
     * init only, irqs off) */
    while (hal_read32(gicd_base + GICD_CTLR) & GICD_CTLR_RWP)
      ;
  }
}

void irqs_enable(void) {
  __asm__ volatile("msr daifclr, #2" ::: "memory"); /* unmask IRQ */
}

void irq_enable(uint32_t irq) {
  if (irq >= 32) {
    /* SPI -> group 1 (served by ICC_IAR1_EL1), then enable */
    uintptr_t grp = gicd_base + GICD_IGROUPR + ((uintptr_t)irq / 32) * 4;
    hal_write32(grp, hal_read32(grp) | (1u << (irq % 32)));
    uintptr_t en = gicd_base + GICD_ISENABLER + ((uintptr_t)irq / 32) * 4;
    hal_write32(en, 1u << (irq % 32));
  } else {
    /* SGI/PPI -> group 1 + enable via THIS hart's redistributor
     * SGI_base frame (PPIs and SGIs are per-cpu) */
    uintptr_t sgi = gicr_self() + GICR_SGI_OFFSET;
    uintptr_t grp = sgi + GICR_IGROUPR0 + ((uintptr_t)irq / 32) * 4;
    hal_write32(grp, hal_read32(grp) | (1u << (irq % 32)));
    uintptr_t en = sgi + GICR_ISENABLER0 + ((uintptr_t)irq / 32) * 4;
    hal_write32(en, 1u << (irq % 32));
  }
}

uint32_t irq_claim(void) {
  uint32_t id = (uint32_t)hal_sysreg_read(icc_iar1_el1) & 0xffffffu;
  if (id >= 1020) /* spurious */
    return 0;
  /* TRIPWIRE (permanent): intid 0 is reserved. The trap API cannot tell
   * it apart from "no interrupt", so irq_complete() would skip the EOI
   * and the interrupt would stay ACTIVE forever (running priority 0 =
   * every interrupt on this hart blocked). Use SGI 1..15. */
  if (id == 0)
    panic("arm64: claimed intid 0 (reserved: 0 means 'no irq')\n");
  return id;
}

void irq_complete(uint32_t irq) {
  if (irq)
    hal_sysreg_write(icc_eoir1_el1, irq);
}

/* arm64 dtb interrupts: 3 cells <type num flags>; type 0 SPI, 1 PPI */
uint32_t irq_parse(const struct dtb_prop *p) {
  uint32_t type = dtb_prop_u32(p, 0);
  uint32_t num = dtb_prop_u32(p, 1);
  if (type == 0)
    return 32 + num; /* SPI */
  return 16 + num;   /* PPI */
}

uint64_t timer_now(void) { return hal_sysreg_read(CNTPCT_EL0); }

uint32_t timer_freq(void) { return (uint32_t)hal_sysreg_read(CNTFRQ_EL0); }

/* EL1 physical timer: one-shot delta in ticks (CNTP_TVAL + enable) */
void timer_arm(uint64_t delta) {
  hal_sysreg_write(CNTP_CTL_EL0, 0);      /* disable, clear pending */
  hal_sysreg_write(CNTP_TVAL_EL0, delta); /* comparator = now + delta */
  hal_sysreg_write(CNTP_CTL_EL0, 1);      /* enable, unmasked */
}

void timer_irq_enable(void) {
  trap_irq_register(IRQ_TIMER_PPI, sched_tick);
  irq_enable(IRQ_TIMER_PPI);
  /* reschedule IPI (SGI 1): another hart made a task runnable */
  trap_irq_register(IRQ_RESCHED_SGI, sched_ipi);
  irq_enable(IRQ_RESCHED_SGI);
}

/* PSCI SYSTEM_OFF. QEMU virt with virtualization=off (no EL2) uses HVC
 * as the conduit; SMC is the fallback for EL2 configs (virt.c psci_conduit). */
static void psci_system_off(void) {
  register long x0 __asm__("x0") = 0x84000008;
  __asm__ volatile("hvc #0"
                   :
                   : "r"(x0)
                   : "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9",
                     "x10", "x11", "x12", "x13", "x14", "x15", "x16", "x17",
                     "x18", "memory", "cc");
  /* not reached when handled */
  register long y0 __asm__("x0") = 0x84000008;
  __asm__ volatile("smc #0"
                   :
                   : "r"(y0)
                   : "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9",
                     "x10", "x11", "x12", "x13", "x14", "x15", "x16", "x17",
                     "x18", "memory", "cc");
}

void poweroff(void) {
  psci_system_off();
  for (;;)
    hal_idle();
}

/* ---- SMP ---- */

/* PSCI conduit: QEMU virt with hvf runs the guest at EL1 and handles
 * PSCI via HVC; EL2 configs use SMC. Try HVC, fall back to SMC on
 * NOT_SUPPORTED (-1). Returns the PSCI status (0 = success). */
static long psci_call(long fn, long a1, long a2, long a3) {
  register long x0 __asm__("x0") = fn;
  register long x1 __asm__("x1") = a1;
  register long x2 __asm__("x2") = a2;
  register long x3 __asm__("x3") = a3;
  __asm__ volatile("hvc #0"
                   : "+r"(x0), "+r"(x1), "+r"(x2), "+r"(x3)
                   :
                   : "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12",
                     "x13", "x14", "x15", "x16", "x17", "memory", "cc");
  if (x0 == -1) { /* NOT_SUPPORTED: retry over SMC */
    x0 = fn;
    x1 = a1;
    x2 = a2;
    x3 = a3;
    __asm__ volatile("smc #0"
                     : "+r"(x0), "+r"(x1), "+r"(x2), "+r"(x3)
                     :
                     : "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12",
                       "x13", "x14", "x15", "x16", "x17", "memory", "cc");
  }
  return x0;
}

#define PSCI_CPU_ON 0xC4000003L

extern "C" void smp_secondary_entry(void); /* percpu.S */

/* PSCI CPU_ON(target_cpu, entry, context_id): target_cpu is the MPIDR
 * (the dtb cpu node's reg), entry a PHYSICAL address (the kernel is
 * 1:1 mapped), context_id the cpu INDEX (the secondary indexes cpus[]
 * with it). The boot cpu may be any MPIDR, so cpus[] indices are
 * MPIDR-independent: the boot cpu is cpu 0. */
void mach_smp_boot_secondaries(unsigned ncpus) {
  for (unsigned c = 1; c < ncpus; c++) {
    long rc = psci_call(PSCI_CPU_ON, (long)smp_cpu_hart(c),
                        (long)smp_secondary_entry, (long)c);
    /* a hart that fails to start is a silent SMP regression: say so */
    if (rc != 0)
      pr_err("moosk: cpu %u (mpidr %u): PSCI CPU_ON failed: %ld\n", c,
             smp_cpu_hart(c), rc);
  }
}

/* reschedule IPI: GIC SGI 1 (IRQ_RESCHED_SGI) to one hart. ICC_SGI1R_EL1
 * carries the target list as a bitmask of Aff0 values (QEMU virt MPIDRs are
 * flat 0..N-1, so Aff1..3 are 0 and the mask bit is the MPIDR itself). */
void mach_ipi_resched(unsigned cpu) {
  uint64_t mpidr = smp_cpu_hart(cpu);
  /* ICC_SGI1R_EL1: [15:0] TargetList, [23:16] Aff1, [27:24] IntID,
   * [39:32] Aff2, [47:44] RS, [55:48] IRM, [63:56] Aff3 */
  uint64_t sgi1r = 1UL << (mpidr & 0xffu); /* TargetList: Aff0 bitmask */
  sgi1r |= (uint64_t)((mpidr >> 8) & 0xffu) << 16;  /* Aff1 */
  sgi1r |= (uint64_t)IRQ_RESCHED_SGI << 24;         /* IntID */
  sgi1r |= (uint64_t)((mpidr >> 16) & 0xffu) << 32; /* Aff2 */
  sgi1r |= (uint64_t)((mpidr >> 32) & 0xffu) << 56; /* Aff3 */
  hal_sysreg_write(icc_sgi1r_el1, sgi1r);
  hal_fence_i();
}

} /* namespace hal */
} /* namespace moos */

/* PSCI CPU_ON entry (percpu.S) calls this before smp_secondary_main:
 * PSCI starts secondaries with MMU and caches OFF. The kernel is 1:1
 * mapped, so code/data still resolve, but Device-nGnRnE memory does not
 * support the exclusive monitors spinlocks need — the MMU must be on
 * before any lock is taken. Same tables as the boot cpu (global). */
extern "C" void smp_secondary_mmu_init(void) {
  moos::hal::mmu_secondary_init();
}
