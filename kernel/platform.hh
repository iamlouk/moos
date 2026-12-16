/* Platform probe (dtb with built-in fallbacks) for QEMU virt machines. */
#ifndef PLATFORM_H
#define PLATFORM_H

#include <stddef.h>
#include <stdint.h>

#include "console.hh"
#include "dtb.hh"
namespace moos {

extern const struct uart_ops *platform_uart_ops;
extern uintptr_t platform_uart_base;
extern uint32_t platform_uart_irq;
extern uint32_t platform_uart_clock;
extern uintptr_t platform_ram_base;
extern size_t platform_ram_size;
extern unsigned platform_ncpus;
extern unsigned platform_nvirtio;
extern moosk::strref platform_model;
/* The user VA window [platform_user_base, platform_user_base +
 * platform_user_size): every user image, stack and mmap region lives inside
 * it (the kernel's own map is outside, which is what makes uvirt_check a
 * security boundary). A platform that cannot map the default base overrides
 * it with the dtb `chosen` properties `moos,user-base` / `moos,user-size`. */
extern uintptr_t platform_user_base;
extern size_t platform_user_size;

void platform_init(const struct dtb_node *root);

} /* namespace moos */

#endif /* PLATFORM_H */
