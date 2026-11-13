#include <stddef.h>
#include <stdint.h>

#include "hal.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "smp.hh"
#include "trap.hh"
#include "trapframe.hh"
namespace moos {

#define MAX_IRQ 256 /* x86 keys handlers by IDT vector */

static trap_irq_fn handlers[MAX_IRQ];

void trap_irq_register(uint32_t irq, trap_irq_fn fn) {
  /* TRIPWIRE (permanent): handlers[] has MAX_IRQ slots and x86_64 keys it
   * by IDT vector — an out-of-range key is a buffer overflow, not a lost
   * handler. Panic loudly instead. */
  if (irq >= MAX_IRQ)
    panic("trap: irq register %u >= MAX_IRQ %d\n", irq, MAX_IRQ);
  handlers[irq] = fn;
}

void trap_irqs_enable(void) { hal::irqs_enable(); }

/* irq-context depth, for the alloc guard (moosk_alloc_may_alloc_check)
 * and for printk's "may I sleep?" decision. PER-TASK, not per-cpu: the
 * timer tick preempts a task and switches to another one, leaving the
 * tick handler on the INTERRUPTED task's stack. A per-cpu counter then
 * stays non-zero while the new task runs, so that task believed it was
 * in an ISR and printk skipped the console tx lock — two harts then
 * interleaved their lines (the snake-arm64 flake). Same reasoning as
 * sched_trap_begin/end. Boot context (no current task) has its own. */
static unsigned boot_irq_depth;

bool trap_in_irq(void) {
  struct task *t = sched_current();
  return t ? t->irq_depth != 0 : boot_irq_depth != 0;
}

void trap_irq_handle(void) {
  uint32_t irq = hal::irq_claim();
  /* EOI before the handler: handlers may switch tasks (timer tick), and
   * GICv3 would mask all same-priority irqs until the EOIR write. */
  hal::irq_complete(irq);
  if (irq)
    trap_irq_run(irq);
}

/* claim-less dispatch: arches that know the vector at trap entry (x86)
 * call this directly with the handler-table key. The depth counter lives
 * here so both dispatch paths mark the irq context for the alloc guard. */
void trap_irq_run(uint32_t key) {
  /* capture the task BEFORE the handler: a tick handler may switch
   * tasks, and the depth must be released on the task whose stack the
   * handler is unwinding, not on whoever runs next */
  struct task *t = sched_current();
  unsigned *depth = t ? &t->irq_depth : &boot_irq_depth;
  (*depth)++;
  if (key && key < MAX_IRQ && handlers[key])
    handlers[key]();
  else
    pr_err("trap: unhandled irq %u\n", key);
  (*depth)--;
}

/* trap-entry sanity (permanent tripwire): a U-mode trap entered with a
 * poisoned sscratch runs the whole handler with tp/sscratch pointing
 * into the user address space — per-cpu reads then corrupt user pages
 * and every per-cpu-derived pointer lies. Catch it at the door. */
void trap_entry_check(void) {
  per_cpu *pc = this_cpu();
  if (pc < &cpus[0] || pc > &cpus[SMP_MAX_CPUS - 1] || pc->id >= SMP_MAX_CPUS ||
      cpus[pc->id].id != pc->id)
    panic("trap: corrupt per-cpu pointer %p (poisoned sscratch/tp?)\n",
          (void *)pc);
  /* the per-cpu pointer can also be a VALID but WRONG cpu's struct (a
   * task resumed on another hart with the old hart's tp). The live stack
   * is the only independent witness: it must belong to the task this
   * cpu believes it runs. */
  sched_check_current("trap entry");
}

/* asm tripwire target (trap_entry EXIT): the C handler corrupted tp.
 * sp = panic_stack_top. C link: referenced from trap_entry.S. */
extern "C" void trap_bad_percpu_exit(void) {
  unsigned long sepc = 0;
  __asm__ volatile("csrr %0, sepc" : "=r"(sepc));
  panic("trap: exit with corrupt tp %p (handler corrupted it), sepc %lx\n",
        (void *)this_cpu(), sepc);
}

/* asm tripwire target (trap_entry): tp/sscratch point outside cpus[] —
 * called with sp = panic_stack_top, before any frame store ran. C link:
 * referenced from trap_entry.S. */
extern "C" void trap_bad_percpu(void) {
  unsigned long sepc = 0, sstat = 0, scause = 0, tp = 0;
  __asm__ volatile("csrr %0, sepc" : "=r"(sepc));
  __asm__ volatile("csrr %0, sstatus" : "=r"(sstat));
  __asm__ volatile("csrr %0, scause" : "=r"(scause));
  __asm__ volatile("mv %0, tp" : "=r"(tp));
  /* NO this_cpu()/sched_current() here: tp/sscratch are the very thing
   * that is poisoned — reading through them faults (the panic would
   * trap-loop on its own load forever). Read the boot cpu's state via
   * the cpus[] SYMBOL (safe): a corrupted cpus[0] means user code wrote
   * kernel memory (e.g. its TLS pointer was clobbered to &cpus by the
   * lost x4). */
  struct task *cur = cpus[0].current;
  panic("trap: entry with poisoned sscratch: tp %lx sepc %lx scause %lx "
        "sstatus %lx | cpus[0]: cur %p kstack %p idle %p\n",
        tp, sepc, scause, sstat, (void *)cur, cpus[0].kstack_top,
        (void *)cpus[0].idle);
}

static int cmd_crash(struct console *con, int argc, const moosk::strref *argv) {
  volatile int *p = NULL;
  (void)con;
  (void)argc;
  (void)argv;
  /* intentional NULL deref (the crash command): the `make analyze`
   * warning it triggers is expected and stays */
  return *p;
}
SHELL_CMD("crash", "force a trap (deref NULL)", cmd_crash);
} /* namespace moos */
