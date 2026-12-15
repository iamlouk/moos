/* Generic trap/irq plumbing; arch dispatch lives in arch/$(ARCH)/trap.c. */
#ifndef TRAP_H
#define TRAP_H

#include <stdint.h>

#include "trapframe.hh"
namespace moos {

typedef void (*trap_irq_fn)(void);

void trap_irq_register(uint32_t irq, trap_irq_fn fn);
void trap_irq_handle(void);      /* claim + dispatch + complete */
void trap_irq_run(uint32_t key); /* dispatch a known handler key */
void trap_irqs_enable(void);
/* true inside a device/timer irq handler (nesting-aware): sleeping is
 * forbidden here (printk drops the console lock when true). Allocation is
 * SAFE in irq context since spinlocks are held with irqs off (see
 * moosk_alloc_may_alloc_check in sched.cc) */
bool trap_in_irq(void);
/* tripwire: called from arch trap entry glue; panics on a corrupt
 * per-cpu pointer (poisoned sscratch/tp) */
void trap_entry_check(void);
/* asm tripwire target (rv64 trap_entry): noreturn. C link: referenced
 * from assembly. */
extern "C" void trap_bad_percpu(void) __attribute__((noreturn));

} /* namespace moos */

#endif /* TRAP_H */
