#include <stdint.h>

#include "dtb.h"
#include "hal.h"
#include "mach.h"
#include "printk.h"
#include "sched.h"
#include "trap.h"
#include "trapframe.h"

/* QEMU aarch64 virt defaults (GICv3), overridden by dtb when present */
static uintptr_t gicd_base = 0x08000000;
static uintptr_t gicr_base = 0x080a0000;

/* GICv3 distributor + redistributor register offsets */
#define GICD_CTLR 0x000
#define GICD_IGROUPR 0x080
#define GICD_ISENABLER 0x100

/* GICR frame offsets (RD_base of cpu 0) */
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

void mach_init(void) {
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

  /* kernel code is -mgeneral-regs-only, but the AArch64 PCS makes
     variadic functions (printk) spill q0-q7 — allow fp/simd access */
  hal_sysreg_write(cpacr_el1, 3u << 20);
  hal_fence_i();

  /* wake cpu 0's redistributor */
  hal_write32(gicr_base + GICR_WAKER, 0);
  while (hal_read32(gicr_base + GICR_WAKER) & GICR_WAKER_CHILDREN_ASLEEP)
    ;

  /* system register access + group 1 enable */
  hal_sysreg_write(icc_sre_el1, 0x7);
  hal_sysreg_write(icc_pmr_el1, 0xff);
  hal_sysreg_write(icc_igrpen1_el1, 1);

  hal_write32(gicd_base + GICD_CTLR, GICD_CTLR_EN_GRP1);
  while (hal_read32(gicd_base + GICD_CTLR) & GICD_CTLR_RWP)
    ;
}

void mach_irqs_enable(void) {
  __asm__ volatile("msr daifclr, #2" ::: "memory"); /* unmask IRQ */
}

void mach_irq_enable(uint32_t irq) {
  if (irq >= 32) {
    /* SPI -> group 1 (served by ICC_IAR1_EL1), then enable */
    uintptr_t grp = gicd_base + GICD_IGROUPR + (irq / 32) * 4;
    hal_write32(grp, hal_read32(grp) | (1u << (irq % 32)));
    uintptr_t en = gicd_base + GICD_ISENABLER + (irq / 32) * 4;
    hal_write32(en, 1u << (irq % 32));
  } else {
    /* SGI/PPI -> group 1 + enable via redistributor SGI_base frame */
    uintptr_t sgi = gicr_base + GICR_SGI_OFFSET;
    uintptr_t grp = sgi + GICR_IGROUPR0 + (irq / 32) * 4;
    hal_write32(grp, hal_read32(grp) | (1u << (irq % 32)));
    uintptr_t en = sgi + GICR_ISENABLER0 + (irq / 32) * 4;
    hal_write32(en, 1u << (irq % 32));
  }
}

uint32_t mach_irq_claim(void) {
  uint32_t id = (uint32_t)hal_sysreg_read(icc_iar1_el1) & 0xffffffu;
  if (id >= 1020) /* spurious */
    return 0;
  return id;
}

void mach_irq_complete(uint32_t irq) {
  if (irq)
    hal_sysreg_write(icc_eoir1_el1, irq);
}

/* arm64 dtb interrupts: 3 cells <type num flags>; type 0 SPI, 1 PPI */
uint32_t mach_irq_parse(const struct dtb_prop *p) {
  uint32_t type = dtb_prop_u32(p, 0);
  uint32_t num = dtb_prop_u32(p, 1);
  if (type == 0)
    return 32 + num; /* SPI */
  return 16 + num;   /* PPI */
}

uint64_t mach_timer_now(void) { return hal_sysreg_read(CNTPCT_EL0); }

uint32_t mach_timer_freq(void) { return (uint32_t)hal_sysreg_read(CNTFRQ_EL0); }

/* EL1 physical timer: one-shot delta in ticks (CNTP_TVAL + enable) */
void mach_timer_arm(uint64_t delta) {
  hal_sysreg_write(CNTP_CTL_EL0, 0);      /* disable, clear pending */
  hal_sysreg_write(CNTP_TVAL_EL0, delta); /* comparator = now + delta */
  hal_sysreg_write(CNTP_CTL_EL0, 1);      /* enable, unmasked */
}

void mach_timer_irq_enable(void) {
  trap_irq_register(IRQ_TIMER_PPI, sched_tick);
  mach_irq_enable(IRQ_TIMER_PPI);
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

void mach_poweroff(void) {
  psci_system_off();
  for (;;)
    hal_idle();
}
