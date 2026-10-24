#include <stdint.h>

#include "hal.h"
#include "printk.h"
#include "sched.h"
#include "trap.h"
#include "trapframe.h"

void trap_sync_dispatch(struct trapframe *tf) {
  sched_trap_begin();
  uint64_t esr = hal_sysreg_read(ESR_EL1);
  pr_dbg("trap: sync esr=%#lx elr=%p\n", esr, (void *)hal_sysreg_read(ELR_EL1));
  uint64_t elr = hal_sysreg_read(ELR_EL1);
  uint64_t far = hal_sysreg_read(FAR_EL1);

  pr_err("trap: esr %lx, elr %p, far %p\n", esr, (void *)elr, (void *)far);

  pr_err("regs:\n");
  for (unsigned i = 0; i < 32; i++)
    pr_err("  x%02u=%016lx%s", i, tf->regs[i], ((i + 1) % 4 == 0) ? "\n" : " ");
  panic("halt");
}

void trap_irq_dispatch(struct trapframe *tf) {
  (void)tf;
  sched_trap_begin();
  /* routine irqs are not logged: tick D: lines interleave with shell
   * output and break tests; unhandled irqs log via pr_err */
  trap_irq_handle();
  sched_trap_end();
}
