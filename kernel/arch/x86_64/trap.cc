/* x86_64 trap dispatch: LAPIC timer tick, IOAPIC/MSI vectors, int $0x80
 * syscalls (rax = nr, rdi/rsi/rdx/r10 = args), and exceptions (user
 * faults kill the task, kernel faults are kernel bugs). */
#include <stdint.h>

#include "hal.h"
#include "mach.h"
#include "moosk.h"
#include "printk.h"
#include "sched.h"
#include "syscall.h"
#include "trap.h"
#include "trapframe.h"
using namespace moos;
using namespace moos::hal;

extern char trap_all[], trap_all_end[], panic_stack_top[];

static const char *regname(unsigned i) {
  static const char *const names[] = {"rax", "rbx", "rcx", "rdx", "rdi",
                                      "rsi", "rbp", "r8",  "r9",  "r10",
                                      "r11", "r12", "r13", "r14", "r15"};
  return names[i];
}

extern "C" void trap_dispatch(struct trapframe *tf) {
  sched_trap_begin();
  unsigned long v = tf->vector;

  if (v == MACH_VEC_SYSCALL) {
    tf->gprs[0] = (unsigned long)sys_call((long)tf->gprs[0], (long)tf->gprs[4],
                                          (long)tf->gprs[5], (long)tf->gprs[3],
                                          (long)tf->gprs[9]);
    sched_trap_end();
    return;
  }

  if (v == MACH_VEC_TIMER) {
    mach_irq_complete(0); /* EOI before the handler: it may switch */
    sched_tick();
    sched_trap_end();
    return;
  }

  /* external vectors: IOAPIC gsis and virtio-pci MSI-X */
  if ((v >= MACH_VEC_EXT && v < MACH_VEC_EXT + 24) || v >= MACH_VEC_MSI) {
    mach_irq_complete(0);
    trap_irq_run(v);
    sched_trap_end();
    return;
  }

  /* ---- synchronous exceptions ---- */
  uint64_t cr2 = 0;
  if (v == 0x0E)
    __asm__ volatile("mov %%cr2, %0" : "=r"(cr2));

  /* guard: a fault inside the trap handler itself would loop forever.
   * The trapping sp may be unusable — run the panic on the panic stack. */
  if ((uintptr_t)tf->rip >= (uintptr_t)trap_all &&
      (uintptr_t)tf->rip < (uintptr_t)trap_all_end) {
    __asm__ volatile("mov %0, %%rsp"
                     :
                     : "r"((uintptr_t)panic_stack_top)
                     : "memory");
    panic("trap loop: vector 0x%lx, rip 0x%lx, cr2 0x%lx", v, tf->rip, cr2);
  }

  if ((tf->cs & 3) == 3) { /* user fault kills the task */
    pr_err("moosk: task fault: vec 0x%lx, rip 0x%lx, cr2 0x%lx, err 0x%lx\n", v,
           tf->rip, cr2, tf->errcode);
    task_do_exit(139); /* SIGSEGV-ish */
  }

  pr_err("trap: vec 0x%lx, rip 0x%lx, cr2 0x%lx, err 0x%lx\n", v, tf->rip, cr2,
         tf->errcode);
  pr_err("regs:\n");
  for (unsigned i = 0; i < 15; i++)
    pr_err("  %s=%016lx%s", regname(i), tf->gprs[i],
           ((i + 1) % 4 == 0) ? "\n" : " ");
  pr_err("  rsp=%016lx rflags=%08lx\n", tf->rsp, tf->rflags);
  panic("halt");
}
