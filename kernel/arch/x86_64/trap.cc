/* x86_64 trap dispatch: LAPIC timer tick, IOAPIC/MSI vectors, int $0x80
 * syscalls (rax = nr, rdi/rsi/rdx/r10 = args), and exceptions (user
 * faults kill the task, kernel faults are kernel bugs). */
#include <stdint.h>

#include "hal_arch.hh"
#include "../../hal.hh"
#include "moosk/moosk.hh"
#include "printk.hh"
#include "sched.hh"
#include "syscall.hh"
#include "trap.hh"
#include "trapframe.hh"

extern char trap_all[], trap_all_end[], panic_stack_top[];

static const char *regname(unsigned i) {
  static const char *const names[] = {"rax", "rbx", "rcx", "rdx", "rdi",
                                      "rsi", "rbp", "r8",  "r9",  "r10",
                                      "r11", "r12", "r13", "r14", "r15"};
  return names[i];
}

extern "C" void trap_dispatch(struct trapframe *tf) {
  moos::sched_trap_begin();
  unsigned long v = tf->vector;

  if (v == moos::hal::vec_syscall) {
    tf->gprs[0] = (unsigned long)moos::sys_call((long)tf->gprs[0], (long)tf->gprs[4],
                                          (long)tf->gprs[5], (long)tf->gprs[3],
                                          (long)tf->gprs[9]);
    moos::sched_trap_end();
    return;
  }

  if (v == moos::hal::vec_timer) {
    moos::hal::irq_complete(0); /* EOI before the handler: it may switch */
    moos::sched_tick();
    moos::sched_trap_end();
    return;
  }

  /* external vectors: IOAPIC gsis and virtio-pci MSI-X */
  if ((v >= moos::hal::vec_ext && v < moos::hal::vec_ext + 24) || v >= moos::hal::vec_msi) {
    moos::hal::irq_complete(0);
    moos::trap_irq_run(v);
    moos::sched_trap_end();
    return;
  }

  /* ---- synchronous exceptions ---- */
  uint64_t cr2 = 0;
  if (v == 0x0E)
    __asm__ volatile("mov %%cr2, %0" : "=r"(cr2));

  /* guard: a fault inside the trap handler itself would loop forever.
   * The trapping sp may be unusable — run the moos::panic on the moos::panic stack. */
  if ((uintptr_t)tf->rip >= (uintptr_t)trap_all &&
      (uintptr_t)tf->rip < (uintptr_t)trap_all_end) {
    __asm__ volatile("mov %0, %%rsp"
                     :
                     : "r"((uintptr_t)panic_stack_top)
                     : "memory");
    moos::panic("trap loop: vector 0x%lx, rip 0x%lx, cr2 0x%lx", v, tf->rip, cr2);
  }

  if ((tf->cs & 3) == 3) { /* user fault kills the task */
    pr_err("moosk: task fault: vec 0x%lx, rip 0x%lx, cr2 0x%lx, err 0x%lx\n", v,
           tf->rip, cr2, tf->errcode);
    moos::task_do_exit(139); /* SIGSEGV-ish */
  }

  pr_err("trap: vec 0x%lx, rip 0x%lx, cr2 0x%lx, err 0x%lx\n", v, tf->rip, cr2,
         tf->errcode);
  pr_err("regs:\n");
  for (unsigned i = 0; i < 15; i++)
    pr_err("  %s=%016lx%s", regname(i), tf->gprs[i],
           ((i + 1) % 4 == 0) ? "\n" : " ");
  pr_err("  rsp=%016lx rflags=%08lx\n", tf->rsp, tf->rflags);
  moos::panic("moos::halt");
}
