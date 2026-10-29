#include <stddef.h>
#include <stdint.h>

#include "hal.hh"
#include "printk.hh"
#include "shell.hh"
#include "trap.hh"
#include "trapframe.hh"
namespace moos {

#define MAX_IRQ 256 /* x86 keys handlers by IDT vector */

static trap_irq_fn handlers[MAX_IRQ];

void trap_irq_register(uint32_t irq, trap_irq_fn fn) { handlers[irq] = fn; }

void trap_irqs_enable(void) { hal::irqs_enable(); }

void trap_irq_handle(void) {
  uint32_t irq = hal::irq_claim();
  /* EOI before the handler: handlers may switch tasks (timer tick), and
   * GICv3 would mask all same-priority irqs until the EOIR write. */
  hal::irq_complete(irq);
  if (irq)
    trap_irq_run(irq);
}

/* claim-less dispatch: arches that know the vector at trap entry (x86)
 * call this directly with the handler-table key */
void trap_irq_run(uint32_t key) {
  if (key && key < MAX_IRQ && handlers[key])
    handlers[key]();
  else
    pr_err("trap: unhandled irq %u\n", key);
}

static int cmd_crash(struct console *con, int argc, const char *const *argv) {
  volatile int *p = NULL;
  (void)con;
  (void)argc;
  (void)argv;
  // TODO: Suppress the `make analyze` warning here.
  return *p;
}
SHELL_CMD("crash", "force a trap (deref NULL)", cmd_crash);
} /* namespace moos */
