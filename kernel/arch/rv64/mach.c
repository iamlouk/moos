#include <stdint.h>

#include "dtb.h"
#include "hal.h"
#include "mach.h"
#include "printk.h"
#include "trapframe.h"

/* QEMU riscv64 virt defaults, overridden by dtb when present */
static uintptr_t plic_base = 0x0c000000;
static uintptr_t clint_base = 0x02000000;
static uint32_t timebase_hz = 10000000;

void mach_init(void) {
  const struct dtb_node *root = dtb_root();
  if (root) {
    const struct dtb_node *n = dtb_find_compatible(root, "riscv,plic0");
    if (n) {
      const struct dtb_prop *reg = dtb_get_prop(n, "reg");
      if (reg)
        plic_base = (uintptr_t)dtb_prop_u64(reg, 0);
    }
    n = dtb_find_compatible(root, "sifive,clint0");
    if (n) {
      const struct dtb_prop *reg = dtb_get_prop(n, "reg");
      if (reg)
        clint_base = (uintptr_t)dtb_prop_u64(reg, 0);
    }
    const struct dtb_node *cpus = dtb_get_child(root, "cpus");
    if (cpus) {
      const struct dtb_prop *tb = dtb_get_prop(cpus, "timebase-frequency");
      if (tb)
        timebase_hz = dtb_prop_u32(tb, 0);
    }
  }
  hal_csr_write(mtvec, (unsigned long)trap_entry);
}

void mach_irqs_enable(void) {
  hal_csr_set(mie, MIE_MEIE);
  hal_csr_set(mstatus, MSTATUS_MIE);
}

/* PLIC, context 0 = hart 0 M-mode (ctx base 0x200000, stride 0x1000) */
void mach_irq_enable(uint32_t irq) {
  uintptr_t plic = plic_base;
  hal_write32(plic + irq * 4, 1); /* priority */
  uintptr_t en = plic + 0x2000 + (irq / 32) * 4;
  hal_write32(en, hal_read32(en) | (1u << (irq % 32)));
}

uint32_t mach_irq_claim(void) { return hal_read32(plic_base + 0x200004); }

void mach_irq_complete(uint32_t irq) {
  if (irq)
    hal_write32(plic_base + 0x200004, irq);
}

/* riscv dtb interrupts: single u32 cell */
uint32_t mach_irq_parse(const struct dtb_prop *p) { return dtb_prop_u32(p, 0); }

uint64_t mach_timer_now(void) { return hal_read64(clint_base + 0xbff8); }

uint32_t mach_timer_freq(void) { return timebase_hz; }

/* QEMU virt sifive test device: 0x5555 = clean exit */
void mach_poweroff(void) {
  hal_write32(0x100000, 0x5555);
  for (;;)
    hal_idle();
}
