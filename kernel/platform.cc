#include <stdint.h>

#include "config.hh"
#if MOOSK_CFG_DRIVERS_UART_NS16550A
#include "drivers/uart/ns16550a/ns16550a.hh"
#endif
#if MOOSK_CFG_DRIVERS_UART_NS16550A_PIO
#include "drivers/uart/ns16550a_pio/ns16550a_pio.hh"
#endif
#if MOOSK_CFG_DRIVERS_UART_PL011
#include "drivers/uart/pl011/pl011.hh"
#endif
#if MOOSK_CFG_DRIVERS_UART_HOST_CONSOLE
#include "arch/host/host-console.hh"
#endif
#if MOOSK_CFG_DRIVERS_VIRTIO
#include "drivers/virtio/virtio.hh"
#endif
#include "drivers/virtio/vrng.hh"
#include "hal.hh"
#include "platform.hh"
#include "printk.hh"
#include "shell.hh"
#include "util.hh"
namespace moos {

/* Built-in defaults for QEMU virt machines, used when dtb is
   missing/incomplete. */
#if MOOSK_CFG_DRIVERS_UART_NS16550A
const struct uart_ops *platform_uart_ops = &hal::ns16550a::ns16550a_uart_ops;
#elif MOOSK_CFG_DRIVERS_UART_NS16550A_PIO
const struct uart_ops *platform_uart_ops =
    &hal::ns16550a_pio::ns16550a_pio_uart_ops;
#elif MOOSK_CFG_DRIVERS_UART_PL011
const struct uart_ops *platform_uart_ops = &hal::pl011::pl011_uart_ops;
#else
#error "no uart driver enabled in the dhall config"
#endif
/* QEMU virt machine defaults (ns16550a @ 0x10000000, irq 10, 3.6864 MHz) */
#define QEMU_VIRT_UART_BASE 0x10000000
#define QEMU_VIRT_UART_IRQ 10
#define QEMU_VIRT_UART_CLOCK_HZ 3686400
#define QEMU_VIRT_RAM_BASE 0x80000000
#define QEMU_VIRT_RAM_DEFAULT_MIB 128

/* The bare-metal user window (user/user.ld's old fixed base, kept): code
 * from the base up, stack top at +0x10000000, anonymous mmap from
 * +0x20000000 (kernel/syscall.cc). */
#define USER_VA_BASE_DEFAULT 0x50000000UL
#define USER_VA_SIZE_DEFAULT 0x30000000UL

uintptr_t platform_user_base = USER_VA_BASE_DEFAULT;
size_t platform_user_size = USER_VA_SIZE_DEFAULT;
uintptr_t platform_uart_base = QEMU_VIRT_UART_BASE;
uint32_t platform_uart_irq = QEMU_VIRT_UART_IRQ;
uint32_t platform_uart_clock = QEMU_VIRT_UART_CLOCK_HZ;
uintptr_t platform_ram_base = QEMU_VIRT_RAM_BASE;
size_t platform_ram_size = QEMU_VIRT_RAM_DEFAULT_MIB << hal::mib_shift;
unsigned platform_ncpus = 1;
unsigned platform_nvirtio = 0;
moosk::strref platform_model = "unknown";

static void probe_uart(const struct dtb_node *root) {
  const struct dtb_node *n = NULL;
  const struct uart_ops *ops = NULL;
#if MOOSK_CFG_DRIVERS_UART_NS16550A_PIO
  if (!ops) { /* x86 pc: port I/O at reg[0] */
    n = moos::dtb_find_compatible(root, "ns16550a-pio");
    if (n)
      ops = &hal::ns16550a_pio::ns16550a_pio_uart_ops;
  }
#endif
#if MOOSK_CFG_DRIVERS_UART_NS16550A
  if (!ops) {
    n = moos::dtb_find_compatible(root, "ns16550a");
    if (n)
      ops = &hal::ns16550a::ns16550a_uart_ops;
  }
#endif
#if MOOSK_CFG_DRIVERS_UART_PL011
  if (!ops) {
    n = moos::dtb_find_compatible(root, "arm,pl011");
    if (n)
      ops = &hal::pl011::pl011_uart_ops;
  }
#endif
#if MOOSK_CFG_DRIVERS_UART_HOST_CONSOLE
  if (!ops) {
    n = moos::dtb_find_compatible(root, "moos,host-console");
    if (n)
      ops = &hal::host_console::host_console_uart_ops;
  }
#endif
  if (!n)
    return;

  const struct dtb_prop *reg = moos::dtb_get_prop(n, "reg");
  const struct dtb_prop *irq = moos::dtb_get_prop(n, "interrupts");
  const struct dtb_prop *clk = moos::dtb_get_prop(n, "clock-frequency");
  if (reg)
    moos::platform_uart_base = (uintptr_t)moos::dtb_prop_u64(reg, 0);
  if (irq)
    moos::platform_uart_irq = hal::irq_parse(irq);
  if (clk)
    moos::platform_uart_clock = moos::dtb_prop_u32(clk, 0);
  moos::platform_uart_ops = ops;
}

/* `chosen`/moos,user-base + moos,user-size: the user window this platform
 * can actually map (the host runner needs it above macOS's 4 GiB
 * __PAGEZERO). Absent = the bare-metal default above. */
static void probe_user_window(const struct dtb_node *root) {
  const struct dtb_node *chosen = moos::dtb_get_child(root, "chosen");
  if (!chosen)
    return;
  const struct dtb_prop *base = moos::dtb_get_prop(chosen, "moos,user-base");
  const struct dtb_prop *size = moos::dtb_get_prop(chosen, "moos,user-size");
  if (!base || !size)
    return;
  uintptr_t b = (uintptr_t)moos::dtb_prop_u64(base, 0);
  size_t n = (size_t)moos::dtb_prop_u64(size, 0);
  /* never trust a malformed window: a zero/short/un-aligned one would turn
   * uvirt_check into a no-op or let a mapping escape it */
  if (!n || n < USER_VA_SIZE_DEFAULT || (b & 0xfff) || (n & 0xfff))
    panic("platform: bad dtb user window [%p,+%zx)\n", (void *)b, n);
  moos::platform_user_base = b;
  moos::platform_user_size = n;
}

static void probe_mem(const struct dtb_node *root) {
  for (const struct dtb_node *c = root->child; c; c = c->sibling) {
    const struct dtb_prop *dt = moos::dtb_get_prop(c, "device_type");
    if (moos::dtb_prop_str(dt) != "memory")
      continue;
    const struct dtb_prop *reg = moos::dtb_get_prop(c, "reg");
    if (reg) {
      moos::platform_ram_base = (uintptr_t)moos::dtb_prop_u64(reg, 0);
      moos::platform_ram_size =
          moos::dtb_prop_u64(reg, 1); /* cells 2,3 = size */
    }
    return;
  }
}

void platform_init(const struct dtb_node *root) {
  if (!root)
    return;

  const struct dtb_prop *model = moos::dtb_get_prop(root, "model");
  if (model)
    moos::platform_model = moos::dtb_prop_str(model);

  probe_mem(root);
  probe_user_window(root);

  const struct dtb_node *cpus = moos::dtb_get_child(root, "cpus");
  if (cpus) {
    unsigned n = 0;
    for (const struct dtb_node *c = cpus->child; c; c = c->sibling)
      if (c->name.starts_with("cpu@")) /* skip cpu-map */
        n++;
    if (n)
      moos::platform_ncpus = n;
  }

#if MOOSK_CFG_DRIVERS_VIRTIO_MMIO
  moos::platform_nvirtio = moos::dtb_count_compatible(root, "virtio,mmio");
#endif
#if MOOSK_CFG_DRIVERS_VIRTIO_PCI
  moos::platform_nvirtio += hal::virtio::virtio_pci_count();
#endif

  probe_uart(root);
}

static int do_poweroff(struct console *con, const char *msg) {
  moos::sh_printf(con, "moosk: %s\n", msg);
  hal::poweroff();
  return 0;
}

SHELL_CMD("poweroff", "power off moosk",
          [](struct console *con, int, const moosk::strref *) {
            return do_poweroff(con, "powering off");
          });

SHELL_CMD("bye", "power off moosk",
          [](struct console *con, int, const moosk::strref *) {
            return do_poweroff(con, "bye");
          });
} /* namespace moos */
