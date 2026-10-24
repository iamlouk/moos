#include <stdint.h>

#include "arch/rv64/hal.h"
#include "platform.h"
#include "printk.h"
#include "shell.h"
#include "trap.h"

#define MAX_IRQ 64

static trap_irq_fn handlers[MAX_IRQ];

void trap_irq_register(uint32_t irq, trap_irq_fn fn) { handlers[irq] = fn; }

void trap_init(void) { hal_csr_write(mtvec, (unsigned long)trap_entry); }

void trap_irqs_enable(void) {
  hal_csr_set(mie, MIE_MEIE);
  hal_csr_set(mstatus, MSTATUS_MIE);
}

void trap_dispatch(struct trapframe *tf) {
  unsigned long mcause = hal_csr_read(mcause);

  if (mcause & (1UL << 63)) { /* async */
    unsigned long cause = mcause & 0xff;
    if (cause == 11) { /* machine external (PLIC) */
      uint32_t irq = platform_plic_claim();
      if (irq < MAX_IRQ && handlers[irq])
        handlers[irq]();
      else
        pr_err("trap: unhandled irq %u\n", irq);
      platform_plic_complete(irq);
      return;
    }
    pr_err("trap: async cause %lu\n", cause);
  } else {
    pr_err("trap: cause %lu, epc %p, tval %p\n", mcause,
           (void *)hal_csr_read(mepc), (void *)hal_csr_read(mtval));
  }

  pr_err("regs:\n");
  for (unsigned i = 0; i < 31; i++)
    pr_err("  x%02u=%016lx%s", i + 1, tf->regs[i],
           ((i + 1) % 4 == 0) ? "\n" : " ");
  panic("halt");
}

static int cmd_crash(int argc, char **argv) {
  volatile int *p = NULL;
  (void)argc;
  (void)argv;
  return *p; /* load access fault -> big fat dump */
}
SHELL_CMD("crash", "force a trap (deref NULL)", cmd_crash);
