#include <stdint.h>

#include "hal.h"
#include "printk.h"
#include "sched.h"
#include "trap.h"
#include "trapframe.h"

void trap_dispatch(struct trapframe *tf) {
  sched_trap_begin();
  unsigned long scause = hal_csr_read(scause);

  if (scause & (1UL << 63)) { /* async */
    unsigned long cause = scause & 0xff;
    if (cause == 9) { /* supervisor external (PLIC) */
      trap_irq_handle();
      sched_trap_end();
      return;
    }
    if (cause == 5) { /* supervisor timer (SBI set_timer) */
      sched_tick();
      sched_trap_end();
      return;
    }
    /* routine ticks/irqs are not logged: 100 D: lines per second
     * interleave with shell output and break tests */
    pr_err("trap: async cause %lu\n", cause);
  } else {
    pr_err("trap: cause %lu, epc %p, tval %p\n", scause,
           (void *)hal_csr_read(sepc), (void *)hal_csr_read(stval));
  }

  pr_err("regs:\n");
  for (unsigned i = 0; i < 31; i++)
    pr_err("  x%02u=%016lx%s", i + 1, tf->regs[i],
           ((i + 1) % 4 == 0) ? "\n" : " ");
  panic("halt");
}
