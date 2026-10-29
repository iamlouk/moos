#include <stdint.h>

#include "drivers/uart/ns16550a/ns16550a.h"
#if defined(__x86_64__)
#include "drivers/uart/ns16550a_pio/ns16550a_pio.h"
#endif
#include "drivers/uart/pl011/pl011.h"
#include "drivers/virtio/virtio.h"
#include "mach.h"
#include "platform.h"
#include "printk.h"
#include "shell.h"
#include "util.h"
using namespace moos::hal::ns16550a;
#if defined(__x86_64__)
using namespace moos::hal::ns16550a_pio;
#endif
using namespace moos::hal::pl011;
using namespace moos::hal::virtio;
namespace moos {
using namespace moos::hal;

/* Built-in defaults for QEMU virt machines, used when dtb is
   missing/incomplete. */
const struct uart_ops *platform_uart_ops = &ns16550a_uart_ops;
uintptr_t platform_uart_base = 0x10000000;
uint32_t platform_uart_irq = 10;
uint32_t platform_uart_clock = 3686400;
uintptr_t platform_ram_base = 0x80000000;
size_t platform_ram_size = 128UL << 20;
unsigned platform_ncpus = 1;
unsigned platform_nvirtio = 0;
const char *platform_model = "unknown";

static void probe_uart(const struct dtb_node *root) {
  const struct dtb_node *n = NULL;
  const struct uart_ops *ops = NULL;
#if defined(__x86_64__)
  if (!ops) { /* x86 pc: port I/O at reg[0] */
    n = dtb_find_compatible(root, "ns16550a-pio");
    if (n)
      ops = &ns16550a_pio_uart_ops;
  }
#endif
  if (!ops) {
    n = dtb_find_compatible(root, "ns16550a");
    if (n)
      ops = &ns16550a_uart_ops;
  }
  if (!ops) {
    n = dtb_find_compatible(root, "arm,pl011");
    if (n)
      ops = &pl011_uart_ops;
  }
  if (!n)
    return;

  const struct dtb_prop *reg = dtb_get_prop(n, "reg");
  const struct dtb_prop *irq = dtb_get_prop(n, "interrupts");
  const struct dtb_prop *clk = dtb_get_prop(n, "clock-frequency");
  if (reg)
    platform_uart_base = (uintptr_t)dtb_prop_u64(reg, 0);
  if (irq)
    platform_uart_irq = mach_irq_parse(irq);
  if (clk)
    platform_uart_clock = dtb_prop_u32(clk, 0);
  platform_uart_ops = ops;
}

static void probe_mem(const struct dtb_node *root) {
  for (const struct dtb_node *c = root->child; c; c = c->sibling) {
    const struct dtb_prop *dt = dtb_get_prop(c, "device_type");
    if (!dt || strcmp((const char *)dt->val, "memory") !=
                   0) /* NOLINT(bugprone-suspicious-string-compare) */
      continue;
    const struct dtb_prop *reg = dtb_get_prop(c, "reg");
    if (reg) {
      platform_ram_base = (uintptr_t)dtb_prop_u64(reg, 0);
      platform_ram_size = dtb_prop_u64(reg, 1); /* cells 2,3 = size */
    }
    return;
  }
}

void platform_init(const struct dtb_node *root) {
  if (!root)
    return;

  const struct dtb_prop *model = dtb_get_prop(root, "model");
  if (model)
    platform_model = (const char *)model->val;

  probe_mem(root);

  const struct dtb_node *cpus = dtb_get_child(root, "cpus");
  if (cpus) {
    unsigned n = 0;
    for (const struct dtb_node *c = cpus->child; c; c = c->sibling)
      if (!strncmp(c->name, "cpu@", 4)) /* skip cpu-map */
        n++;
    if (n)
      platform_ncpus = n;
  }

  platform_nvirtio =
      dtb_count_compatible(root, "virtio,mmio") + virtio_pci_count();

  probe_uart(root);
}

static int cmd_poweroff(int argc, char **argv) {
  (void)argc;
  (void)argv;
  sh_printf("moosk: powering off\n");
  mach_poweroff();
  return 0;
}
SHELL_CMD("poweroff", "power off moosk", cmd_poweroff);

static int cmd_bye(int argc, char **argv) {
  (void)argc;
  (void)argv;
  sh_printf("moosk: bye\n");
  mach_poweroff();
  return 0;
}
SHELL_CMD("bye", "power off moosk", cmd_bye);
} /* namespace moos */
