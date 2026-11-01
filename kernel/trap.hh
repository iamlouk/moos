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
/* true inside a device/timer irq handler (nesting-aware): allocation and
 * sleeping are forbidden here (asserts panic via the alloc guard hook) */
bool trap_in_irq(void);
/* tripwire: called from arch trap entry glue; panics on a corrupt
 * per-cpu pointer (poisoned sscratch/tp) */
void trap_entry_check(void);
/* asm tripwire target (rv64 trap_entry): noreturn. C link: referenced
 * from assembly. */
extern "C" void trap_bad_percpu(void) __attribute__((noreturn));

} /* namespace moos */

#endif /* TRAP_H */
