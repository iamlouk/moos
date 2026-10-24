#include <stdint.h>

#include "arch/rv64/hal.h"
#include "drivers/uart/ns16550a/ns16550a.h"
#include "platform.h"
#include "printk.h"
#include "shell.h"
#include "util.h"

/* Built-in defaults for QEMU riscv64 virt, used when dtb is missing/incomplete.
 */
const struct uart_ops *platform_uart_ops = &ns16550a_uart_ops;
uintptr_t platform_uart_base = 0x10000000;
uint32_t platform_uart_irq = 10;
uint32_t platform_uart_clock = 3686400;
uintptr_t platform_clint_base = 0x02000000;
uintptr_t platform_plic_base = 0x0c000000;
uint32_t platform_timebase_hz = 10000000;
size_t platform_ram_size = 128UL << 20;
unsigned platform_ncpus = 1;
unsigned platform_nvirtio = 0;
const char *platform_model = "unknown";

static void probe_uart(const struct dtb_node *root) {
  const struct dtb_node *n = dtb_find_compatible(root, "ns16550a");
  if (!n)
    return;
  const struct dtb_prop *reg = dtb_get_prop(n, "reg");
  const struct dtb_prop *irq = dtb_get_prop(n, "interrupts");
  const struct dtb_prop *clk = dtb_get_prop(n, "clock-frequency");
  if (reg)
    platform_uart_base = dtb_prop_u64(reg, 0);
  if (irq)
    platform_uart_irq = dtb_prop_u32(irq, 0);
  if (clk)
    platform_uart_clock = dtb_prop_u32(clk, 0);
  platform_uart_ops = &ns16550a_uart_ops;
}

static void probe_mem(const struct dtb_node *root) {
  for (const struct dtb_node *c = root->child; c; c = c->sibling) {
    const struct dtb_prop *dt = dtb_get_prop(c, "device_type");
    if (!dt || strcmp((const char *)dt->val, "memory"))
      continue;
    const struct dtb_prop *reg = dtb_get_prop(c, "reg");
    if (reg)
      platform_ram_size = dtb_prop_u64(reg, 1); /* cells 2,3 = size */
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
    const struct dtb_prop *tb = dtb_get_prop(cpus, "timebase-frequency");
    if (tb)
      platform_timebase_hz = dtb_prop_u32(tb, 0);
    unsigned n = 0;
    for (const struct dtb_node *c = cpus->child; c; c = c->sibling)
      if (!strncmp(c->name, "cpu@", 4)) /* skip cpu-map */
        n++;
    if (n)
      platform_ncpus = n;
  }

  const struct dtb_node *clint = dtb_find_compatible(root, "sifive,clint0");
  if (clint) {
    const struct dtb_prop *reg = dtb_get_prop(clint, "reg");
    if (reg)
      platform_clint_base = dtb_prop_u64(reg, 0);
  }
  const struct dtb_node *plic = dtb_find_compatible(root, "riscv,plic0");
  if (plic) {
    const struct dtb_prop *reg = dtb_get_prop(plic, "reg");
    if (reg)
      platform_plic_base = dtb_prop_u64(reg, 0);
  }

  platform_nvirtio = dtb_count_compatible(root, "virtio,mmio");

  probe_uart(root);
}

/* PLIC, context 0 = hart 0 M-mode (QEMU virt: ctx base 0x200000, stride 0x1000)
 */
void platform_plic_enable(uint32_t irq) {
  uintptr_t plic = platform_plic_base;
  hal_write32(plic + irq * 4, 1); /* priority */
  uintptr_t en = plic + 0x2000 + (irq / 32) * 4;
  hal_write32(en, hal_read32(en) | (1u << (irq % 32)));
}

uint32_t platform_plic_claim(void) {
  return hal_read32(platform_plic_base + 0x200004);
}

void platform_plic_complete(uint32_t irq) {
  if (irq)
    hal_write32(platform_plic_base + 0x200004, irq);
}

/* QEMU virt sifive test device: 0x5555 = clean exit. */
#define TEST_DEVICE_BASE 0x100000UL
#define FINISHER_PASS 0x5555u

void platform_poweroff(void) { hal_write32(TEST_DEVICE_BASE, FINISHER_PASS); }

static int cmd_poweroff(int argc, char **argv) {
  (void)argc;
  (void)argv;
  printk("moosk: powering off\n");
  platform_poweroff();
  return 0;
}
SHELL_CMD("poweroff", "power off moosk", cmd_poweroff);

static int cmd_bye(int argc, char **argv) {
  (void)argc;
  (void)argv;
  printk("moosk: bye\n");
  platform_poweroff();
  return 0;
}
SHELL_CMD("bye", "power off moosk", cmd_bye);
