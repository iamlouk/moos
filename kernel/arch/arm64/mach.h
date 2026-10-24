/* arm64 machine glue: GICv2, generic timer, PSCI poweroff. */
#ifndef MACH_H
#define MACH_H

#include <stdint.h>

#include "dtb.h"

void mach_init(void);
void mach_mmu_init(uintptr_t ram_base, unsigned long ram_size);
void mach_irqs_enable(void);
void mach_irq_enable(uint32_t irq);
uint32_t mach_irq_claim(void);
void mach_irq_complete(uint32_t irq);
uint32_t mach_irq_parse(const struct dtb_prop *p);
uint64_t mach_timer_now(void);
uint32_t mach_timer_freq(void);
void mach_timer_arm(uint64_t delta_ticks); /* schedule a timer irq */
void mach_timer_irq_enable(void);          /* unmask timer irqs */
void mach_poweroff(void);

#endif /* MACH_H */
