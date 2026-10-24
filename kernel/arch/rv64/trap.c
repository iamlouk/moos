#include <stdint.h>

#include "hal.h"
#include "printk.h"
#include "trap.h"
#include "trapframe.h"

void trap_dispatch(struct trapframe *tf) {
  unsigned long mcause = hal_csr_read(mcause);
  pr_dbg("trap: mcause=%#lx epc=%p\n", mcause,
         (void *)hal_csr_read(mepc));

  if (mcause & (1UL << 63)) { /* async */
    unsigned long cause = mcause & 0xff;
    if (cause == 11) { /* machine external (PLIC) */
      trap_irq_handle();
      return;
    }
    pr_err("trap: async cause %lu\n", cause);
  } else {
    pr_err("trap: cause %lu, epc %p, tval %p\n", mcause,
           (void *)hal_csr_read(mepc), (void *)hal_csr_read(mtval));
  }

  pr_err("regs:\n");
  for (unsigned i = 0; i < 31; i++)
    pr_err("  x%02u=%016lx%s", i + 1, tf->regs[i],
           ((i + 1) % 4 == 0) ? "\n" : " ");
  panic("halt");
}
