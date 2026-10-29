#include <stdint.h>

#include "hal_arch.hh"
#include "../../hal.hh"
#include "printk.hh"
#include "sched.hh"
#include "syscall.hh"
#include "trap.hh"
#include "trapframe.hh"

#define EC_SVC64 0x15 /* SVC instruction execution, AArch64 state */

/* called from SAVE_REGS' entry guard (trap_entry.S) when a sync
 * fault's elr is inside the trap-handler code itself — the handler is
 * faulting (often a corrupt sp: the first stp of SAVE_REGS). arg is
 * the trapping sp; we run on the dedicated moos::panic stack by then. */
extern "C" void trap_loop_panic(unsigned long trapping_sp) {
  moos::panic("trap loop: esr 0x%lx, elr 0x%lx, far 0x%lx, sp 0x%lx",
        hal_sysreg_read(esr_el1), hal_sysreg_read(elr_el1),
        hal_sysreg_read(far_el1), trapping_sp);
}

extern "C" void trap_sync_dispatch(struct trapframe *tf) {
  moos::sched_trap_begin();
  uint64_t esr = hal_sysreg_read(ESR_EL1);
  uint32_t ec = (uint32_t)(esr >> 26);

  if (ec == EC_SVC64) { /* moosk syscall: x8 = nr, x0..x3 = args.
                         * arm64 ELR on SVC already holds the return
                         * address — do NOT skip an extra instruction
                         * (rv64 ecall semantics differ). */
    long ret = moos::sys_call((long)tf->regs[8], (long)tf->regs[0], (long)tf->regs[1],
                        (long)tf->regs[2], (long)tf->regs[3]);
    tf->regs[0] = (unsigned long)ret;
    moos::sched_trap_end();
    return;
  }

  /* faults from EL0 kill the task; kernel faults are kernel bugs */
  if ((tf->spsr & 0xf) == 0) {
    pr_err("moosk: task fault: esr 0x%lx, elr 0x%lx, far 0x%lx\n", esr, tf->elr,
           hal_sysreg_read(FAR_EL1));
    moos::task_do_exit(139); /* SIGSEGV-ish */
  }

  uint64_t elr = hal_sysreg_read(ELR_EL1);
  uint64_t far = hal_sysreg_read(FAR_EL1);

  pr_err("trap: esr %lx, elr %p, far %p\n", esr, (void *)elr, (void *)far);

  pr_err("regs:\n");
  for (unsigned i = 0; i < 32; i++)
    pr_err("  x%02u=%016lx%s", i, tf->regs[i], ((i + 1) % 4 == 0) ? "\n" : " ");
  moos::panic("moos::halt");
}

extern "C" void trap_irq_dispatch(struct trapframe *tf) {
  (void)tf;
  moos::sched_trap_begin();
  /* routine irqs are not logged: tick D: lines interleave with shell
   * output and break tests; unhandled irqs log via pr_err */
  moos::trap_irq_handle();
  moos::sched_trap_end();
}
