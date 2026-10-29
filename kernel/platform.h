/* Platform probe (dtb with built-in fallbacks) for QEMU virt machines. */
#ifndef PLATFORM_H
#define PLATFORM_H

#include <stddef.h>
#include <stdint.h>

#include "console.h"
#include "dtb.h"
#ifdef __cplusplus
namespace moos {

extern const struct uart_ops *platform_uart_ops;
extern uintptr_t platform_uart_base;
extern uint32_t platform_uart_irq;
extern uint32_t platform_uart_clock;
extern uintptr_t platform_ram_base;
extern size_t platform_ram_size;
extern unsigned platform_ncpus;
extern unsigned platform_nvirtio;
extern const char *platform_model;

void platform_init(const struct dtb_node *root);

} /* namespace moos */
#endif

#endif /* PLATFORM_H */
