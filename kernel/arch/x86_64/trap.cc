/* x86_64 trap dispatch: LAPIC timer tick, LAPIC reschedule IPI (SMP),
 * IOAPIC/MSI vectors, int $0x80 syscalls (rax = nr, rdi/rsi/rdx/r10 =
 * args), and exceptions (user faults kill the task, kernel faults are
 * kernel bugs). */
#include <stdint.h>

#include "hal_arch.hh"
#include "../../hal.hh"
#include "moosk/moosk.hh"
#include "printk.hh"
#include "sched.hh"
#include "smp.hh"
#include "syscall.hh"
#include "trap.hh"
#include "trapframe.hh"

extern char trap_all[], trap_all_end[], panic_stack_top[];

/* asm tripwire targets (trap_entry.S / switch.S): the per-cpu base
 * (%gs:0) is corrupt. NO this_cpu() here — it reads the very thing that
 * is poisoned; read the boot cpu's state via the cpus[] symbol (safe). */
extern "C" void x86_trap_bad_percpu(void) {
  moos::panic("trap: entry with corrupt per-cpu base, cpu0 current %p\n",
              (void *)moos::cpus[0].current);
}
extern "C" void x86_trap_bad_percpu_exit(void) {
  moos::panic("trap: exit with corrupt per-cpu base, cpu0 current %p\n",
              (void *)moos::cpus[0].current);
}
extern "C" void x86_trap_bad_percpu_switch(void) {
  moos::panic("task_switch: per_cpu arg outside cpus[], cpu0 current %p\n",
              (void *)moos::cpus[0].current);
}

static const char *regname(unsigned i) {
  static const char *const names[] = {"rax", "rbx", "rcx", "rdx", "rdi",
                                      "rsi", "rbp", "r8",  "r9",  "r10",
                                      "r11", "r12", "r13", "r14", "r15"};
  return names[i];
}

extern "C" void trap_dispatch(struct trapframe *tf) {
  moos::trap_entry_check();
  moos::sched_trap_begin();
  /* big kernel lock (SMP stopgap): traps from user (cs&3 == 3) take it,
   * kernel-origin traps already hold it (or are BKL-free sched/irq
   * code) — same convention as arm64/rv64 */
  bool from_user = (tf->cs & 3) == 3;
  moos::bkl_trap_begin(from_user, tf->vector >= moos::hal::vec_timer ? "irq"
                                                                  : "sync");
  unsigned long v = tf->vector;

  if (v == moos::hal::vec_syscall) {
    tf->gprs[0] = (unsigned long)moos::sys_call(
        (long)tf->gprs[0], (long)tf->gprs[4], (long)tf->gprs[5],
        (long)tf->gprs[3], (long)tf->gprs[9]);
    moos::bkl_trap_end(from_user);
    moos::sched_trap_end();
    return;
  }

  if (v == moos::hal::vec_timer) {
    moos::hal::irq_complete(0); /* EOI before the handler: it may switch */
    moos::sched_tick();
    moos::bkl_trap_end(from_user);
    moos::sched_trap_end();
    return;
  }

  if (v == moos::hal::vec_ipi) {
    /* reschedule IPI from another cpu (LAPIC fixed IPI): EOI, then
     * re-check the shared ready queue */
    moos::hal::irq_complete(0);
    moos::sched_ipi();
    moos::bkl_trap_end(from_user);
    moos::sched_trap_end();
    return;
  }

  /* external vectors: IOAPIC gsis and virtio-pci MSI-X (all routed
   * to the boot cpu: IOAPIC dest APIC id 0, MSI-X dest 0) */
  if ((v >= moos::hal::vec_ext && v < moos::hal::vec_ext + 24) ||
      v >= moos::hal::vec_msi) {
    moos::hal::irq_complete(0);
    moos::trap_irq_run(v);
    moos::bkl_trap_end(from_user);
    moos::sched_trap_end();
    return;
  }

  uint64_t cr2 = 0;
  if (v == 0x0E)
    __asm__ volatile("mov %%cr2, %0" : "=r"(cr2));

  /* guard: a fault inside the trap handler itself would loop forever.
   * The trapping sp may be unusable — run the moos::panic on the moos::panic
   * stack. */
  if ((uintptr_t)tf->rip >= (uintptr_t)trap_all &&
      (uintptr_t)tf->rip < (uintptr_t)trap_all_end) {
    __asm__ volatile("mov %0, %%rsp"
                     :
                     : "r"((uintptr_t)panic_stack_top)
                     : "memory");
    moos::panic("trap loop: vector 0x%lx, rip 0x%lx, cr2 0x%lx", v, tf->rip,
                cr2);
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
