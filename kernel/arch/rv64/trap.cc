#include <stdint.h>

#include "hal_arch.hh"
#include "../../hal.hh"
#include "../../smp.hh"
#include "printk.hh"
#include "sched.hh"
#include "syscall.hh"
#include "trap.hh"
#include "trapframe.hh"

/* asm symbol (trap_entry.S); trap_entry itself comes from trapframe.hh */
extern "C" void trap_handlers_end(void);

/* called from trap_entry's loop guard (trap_entry.S) when a fault's
 * epc is inside the trap-entry code itself — the handler is faulting */
extern "C" void trap_loop_panic(void) {
  moos::panic("trap loop: scause 0x%lx, epc 0x%lx, tval 0x%lx",
              hal_csr_read(scause), hal_csr_read(sepc), hal_csr_read(stval));
}

extern "C" void trap_dispatch(struct trapframe *tf) {
  moos::trap_entry_check();
  moos::sched_trap_begin();
  unsigned long scause = hal_csr_read(scause);
  /* big kernel lock (SMP stopgap): U-mode traps take it, S-mode ones
   * already hold it (or are BKL-free sched/irq code) */
  bool from_user = !(tf->sstatus & SSTATUS_SPP);
  moos::bkl_trap_begin(from_user, (scause & (1UL << 63)) ? "irq" : "sync");

  if (scause & (1UL << 63)) { /* async */
    unsigned long cause = scause & 0xff;
    if (cause == 9) { /* supervisor external (PLIC) */
      moos::trap_irq_handle();
      moos::bkl_trap_end(from_user);
      moos::sched_trap_end();
      return;
    }
    if (cause == 5) { /* supervisor timer (SBI set_timer) */
      moos::sched_tick();
      moos::bkl_trap_end(from_user);
      moos::sched_trap_end();
      return;
    }
    if (cause == 1) { /* supervisor software: reschedule IPI (SBI send_ipi) */
      hal_csr_clear(sip, 1UL << 1); /* SSIP */
      moos::sched_ipi();
      moos::bkl_trap_end(from_user);
      moos::sched_trap_end();
      return;
    }
    /* routine ticks/irqs are not logged: 100 D: lines per second
     * interleave with shell output and break tests */
    pr_err("trap: async cause %lu\n", cause);
  } else {
    unsigned long cause = scause & 0xff;
    if (cause == 8 || cause == 9) { /* ecall from U/S: moosk syscall */
      tf->sepc += 4;
      /* regs[n] = x(n+1): a0..a3 = regs[9..12], a7 = regs[16] */
      long ret = moos::sys_call((long)tf->regs[16], (long)tf->regs[9],
                                (long)tf->regs[10], (long)tf->regs[11],
                                (long)tf->regs[12]);
      tf->regs[9] = (unsigned long)ret;
      moos::bkl_trap_end(from_user);
      moos::sched_trap_end();
      return;
    }

    /* faults from U-mode kill the task; kernel faults are kernel bugs */
    if (!(tf->sstatus & SSTATUS_SPP)) {
      struct moos::task *cur = moos::sched_current();
      pr_err("moosk: task '%v' fault: cause %lu, epc 0x%lx, tval 0x%lx\n",
             cur ? cur->name->arg() : moosk::strarg{"?", 1}, cause, tf->sepc,
             hal_csr_read(stval));
      moos::task_do_exit(139); /* SIGSEGV-ish */
    }

    pr_err("trap: cause %lu, epc %p, tval %p\n", cause,
           (void *)hal_csr_read(sepc), (void *)hal_csr_read(stval));
    /* per-cpu + poor-man's backtrace (scan the kernel stack for text
     * pointers). kstack_top corrupted = the cpus[] array was written
     * through a bad pointer — say so loudly. */
    {
      moos::per_cpu *pc = moos::this_cpu();
      pr_err("trap: per-cpu %p: cur %p kstack_top %p idle %p\n", (void *)pc,
             (void *)pc->current, pc->kstack_top, (void *)pc->idle);
      /* scan from the TRAPPING sp (in the frame), not the handler's */
      unsigned long sp = tf->regs[1]; /* x2 slot = trapping sp */
      unsigned long top = (unsigned long)pc->kstack_top;
      if (sp < top && top - sp < 65536)
        for (unsigned long a = sp; a < top; a += 8) {
          unsigned long v = *(unsigned long *)a;
          if (v >= (unsigned long)&trap_entry &&
              v < (unsigned long)&trap_handlers_end)
            pr_err("  bt: %p: %p\n", (void *)a, (void *)v);
        }
      else
        pr_err("  bt: sp %lx vs kstack_top %lx: no scan\n", sp, top);
    }
  }

  pr_err("regs:\n");
  for (unsigned i = 0; i < 31; i++)
    pr_err("  x%02u=%016lx%s", i + 1, tf->regs[i],
           ((i + 1) % 4 == 0) ? "\n" : " ");
  moos::panic("moos::halt");
}
