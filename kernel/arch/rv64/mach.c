#include <stdint.h>

#include "dtb.h"
#include "hal.h"
#include "mach.h"
#include "printk.h"
#include "trapframe.h"

/* QEMU riscv64 virt defaults, overridden by dtb when present */
static uintptr_t plic_base = 0x0c000000;
static uint32_t timebase_hz = 10000000;

/* ---- Sv39 MMU: 1:1 map of low MMIO + RAM ---- */
#define PTE_V (1UL << 0)
#define PTE_R (1UL << 1)
#define PTE_W (1UL << 2)
#define PTE_X (1UL << 3)
#define PTE_A (1UL << 6)
#define PTE_D (1UL << 7)
#define PTE_LEAF (PTE_V | PTE_R | PTE_W | PTE_X | PTE_A | PTE_D)

static uint64_t l2pt[512] __attribute__((aligned(4096)));
static uint64_t l1pt[512] __attribute__((aligned(4096)));

void mach_mmu_init(uintptr_t ram_base, unsigned long ram_size) {
  /* root entry 0: 1 GiB leaf over low MMIO (test, plic, uart, virtio) */
  l2pt[0] = PTE_LEAF;
  /* root entry for RAM -> level-1 table, 2 MiB leaves, 1:1.
   * leaf/table PTEs carry the PPN at bit 10: pa >> 2 */
  l2pt[ram_base >> 30] = ((uintptr_t)l1pt >> 2) | PTE_V;
  for (unsigned long i = 0; i < ((ram_size + (2UL << 20) - 1) >> 21); i++)
    l1pt[i] = ((ram_base + (i << 21)) >> 2) | PTE_LEAF;

  hal_csr_write(satp, (8UL << 60) | ((uintptr_t)l2pt >> 12));
  __asm__ volatile("sfence.vma zero, zero" ::: "memory");
  printk("moosk: mmu: sv39, 1:1 enabled\n");
}

void mach_init(void) {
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
   * re-enable it or no PLIC irq ever reaches us. */
  hal_write32(plic_base + 0x201000, 0);
  hal_csr_write(stvec, (unsigned long)trap_entry);
}

void mach_irqs_enable(void) {
  /* no STIE yet: mtimecmp is pending at boot; M3 wires SBI set_timer */
  hal_csr_set(sie, SIE_SEIE | SIE_SSIE);
  hal_csr_set(sstatus, SSTATUS_SIE);
}

/* PLIC, context 1 = hart 0 S-mode (enable stride 0x80, ctx base 0x200000) */
void mach_irq_enable(uint32_t irq) {
  uintptr_t plic = plic_base;
  hal_write32(plic + irq * 4, 1); /* priority */
  uintptr_t en = plic + 0x2080 + (irq / 32) * 4;
  hal_write32(en, hal_read32(en) | (1u << (irq % 32)));
}

uint32_t mach_irq_claim(void) { return hal_read32(plic_base + 0x201004); }

void mach_irq_complete(uint32_t irq) {
  if (irq)
    hal_write32(plic_base + 0x201004, irq);
}

/* riscv dtb interrupts: single u32 cell */
uint32_t mach_irq_parse(const struct dtb_prop *p) { return dtb_prop_u32(p, 0); }

uint64_t mach_timer_now(void) {
  /* CLINT mtime MMIO is M-mode-only under OpenSBI PMP; read the S-mode
   * time CSR (OpenSBI sets mcounteren so rdtime does not trap). */
  return hal_csr_read(time);
}

uint32_t mach_timer_freq(void) { return timebase_hz; }

/* SBI set_timer: schedule a supervisor timer irq delta timebase units
 * from now. Takes ABSOLUTE time (Linux does now + delta too). TIME
 * extension first, legacy ecall fallback.
 * SBI ecalls return {error, value} in a0/a1 and clobber a1-a5 — the
 * clobber list is load-bearing. */
#define SBI_ECALL_CLOBBERS                                                     \
  "memory", "a1", "a2", "a3", "a4", "a5", "t0", "t1", "t2", "t3", "t4", "t5"

void mach_timer_arm(uint64_t delta) {
  unsigned long when = hal_csr_read(time) + delta;
  register long a0 __asm__("a0") = (long)when;
  register long a6 __asm__("a6") = 0;
  register long a7 __asm__("a7") = 0x54494D45; /* "TIME" */
  __asm__ volatile("ecall"
                   : "+r"(a0), "+r"(a6), "+r"(a7)
                   :
                   : SBI_ECALL_CLOBBERS);
  if (a0 < 0) { /* legacy set_timer (ext 0, fid 0) */
    a0 = (long)when;
    a6 = 0;
    a7 = 0;
    __asm__ volatile("ecall"
                     : "+r"(a0), "+r"(a6), "+r"(a7)
                     :
                     : SBI_ECALL_CLOBBERS);
  }
}

void mach_timer_irq_enable(void) {
  /* pending boot STIP clears once the first set_timer re-arms mtimecmp */
  hal_csr_set(sie, SIE_STIE);
}

/* QEMU virt sifive test device: 0x5555 = clean exit */
void mach_poweroff(void) {
  hal_write32(0x100000, 0x5555);
  for (;;)
    hal_idle();
}
