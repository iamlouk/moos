#include <stddef.h>
#include <stdint.h>

#include "mach.h"
#include "printk.h"
#include "shell.h"
#include "trap.h"
#include "trapframe.h"
namespace moos {
using namespace moos::hal;

#define MAX_IRQ 256 /* x86 keys handlers by IDT vector */

static trap_irq_fn handlers[MAX_IRQ];

void trap_irq_register(uint32_t irq, trap_irq_fn fn) { handlers[irq] = fn; }

void trap_irqs_enable(void) { mach_irqs_enable(); }

void trap_irq_handle(void) {
  uint32_t irq = mach_irq_claim();
  /* EOI before the handler: handlers may switch tasks (timer tick), and
   * GICv3 would mask all same-priority irqs until the EOIR write. */
  mach_irq_complete(irq);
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

static int cmd_crash(int argc, char **argv) {
  volatile int *p = NULL;
  (void)argc;
  (void)argv;
  // TODO: Suppress the `make analyze` warning here.
  return *p;
}
SHELL_CMD("crash", "force a trap (deref NULL)", cmd_crash);
} /* namespace moos */
