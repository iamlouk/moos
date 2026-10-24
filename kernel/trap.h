/* M-mode trap dispatch + irq registration. */
#ifndef TRAP_H
#define TRAP_H

#include <stdint.h>

#include "arch/rv64/trap.h"

typedef void (*trap_irq_fn)(void);

void trap_init(void);
void trap_irqs_enable(void);
void trap_irq_register(uint32_t irq, trap_irq_fn fn);
void trap_dispatch(struct trapframe *tf);

#endif /* TRAP_H */
