/* Platform map (QEMU riscv64 virt), dtb overrides, PLIC, poweroff. */
#ifndef PLATFORM_H
#define PLATFORM_H

#include <stddef.h>
#include <stdint.h>

#include "console.h"
#include "dtb.h"

extern const struct uart_ops *platform_uart_ops;
extern uintptr_t platform_uart_base;
extern uint32_t platform_uart_irq;
extern uint32_t platform_uart_clock;
extern uintptr_t platform_clint_base;
extern uintptr_t platform_plic_base;
extern uint32_t platform_timebase_hz;
extern size_t platform_ram_size;
extern unsigned platform_ncpus;
extern unsigned platform_nvirtio;
extern const char *platform_model;

void platform_init(const struct dtb_node *root);

/* PLIC, context 0 = hart 0 M-mode */
void platform_plic_enable(uint32_t irq);
uint32_t platform_plic_claim(void);
void platform_plic_complete(uint32_t irq);

void platform_poweroff(void);

#endif /* PLATFORM_H */
