/* Generic trap/irq plumbing; arch dispatch lives in arch/$(ARCH)/trap.c. */
#ifndef TRAP_H
#define TRAP_H

#include <stdint.h>

#include "trapframe.h"
#ifdef __cplusplus
namespace moos {

typedef void (*trap_irq_fn)(void);

void trap_irq_register(uint32_t irq, trap_irq_fn fn);
void trap_irq_handle(void);      /* claim + dispatch + complete */
void trap_irq_run(uint32_t key); /* dispatch a known handler key */
void trap_irqs_enable(void);

} /* namespace moos */
#endif

#endif /* TRAP_H */
