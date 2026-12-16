#include <stdint.h>

#include "hal_arch.hh"
#include "../../hal.hh"
#include "printk.hh"
#include "sched.hh"
#include "syscall.hh"
#include "trap.hh"
#include "trapframe.hh"

/* User syscalls: BRK instruction execution, AArch64 state. Not SVC: the
 * host runner is a user process of the host OS, and that kernel owns every
 * SVC (it would execute the guest's syscall number as a host syscall).
 * BRK traps to EL1 here and raises SIGTRAP there, so one user ABI works on
 * both. Unlike SVC, ELR holds the BRK instruction itself, so it must be
 * skipped explicitly. */
#define EC_BRK64 0x3c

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
  /* big kernel lock (SMP stopgap): EL0 traps take it, EL1 traps already
   * hold it (or are BKL-free sched/irq code). SPSR_EL1 M[3:0] == 0 is
   * EL0t, i.e. the trap came from user mode. */
  bool from_user = (tf->spsr & 0xf) == 0;
  moos::bkl_trap_begin(from_user, "sync");
  uint64_t esr = hal_sysreg_read(ESR_EL1);
  uint32_t ec = (uint32_t)(esr >> 26);

  if (ec == EC_BRK64) { /* moosk syscall: x8 = nr, x0..x3 = args. */
    tf->elr += 4;       /* ELR holds the BRK itself (rv64/arm64 SVC do not) */
    long ret =
        moos::sys_call((long)tf->regs[8], (long)tf->regs[0], (long)tf->regs[1],
                       (long)tf->regs[2], (long)tf->regs[3]);
    tf->regs[0] = (unsigned long)ret;
    moos::bkl_trap_end(from_user);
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
  moos::sched_trap_begin();
  /* an irq taken while EL0 ran must take the BKL (the interrupted user
   * task does not hold it); an irq nested in EL1 kernel code must not
   * (that context already holds it, or is BKL-free sched/irq code) */
  bool from_user = (tf->spsr & 0xf) == 0;
  moos::bkl_trap_begin(from_user, "irq");
  /* routine irqs are not logged: tick D: lines interleave with shell
   * output and break tests; unhandled irqs log via pr_err */
  moos::trap_irq_handle();
  moos::bkl_trap_end(from_user);
  moos::sched_trap_end();
}
