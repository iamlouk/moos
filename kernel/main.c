/* moosk kernel entry. */
#include <stdint.h>

#include "console.h"
#include "dtb.h"
#include "fs/9p/9p.h"
#include "platform.h"
#include "printk.h"
#include "shell.h"
#include "time.h"
#include "trap.h"

void kmain(unsigned long hartid, unsigned long dtb_addr) {
  /* QEMU hands hartid in a0, dtb pointer in a1 (-bios none). */
  const struct dtb_node *dtb = dtb_parse((const void *)dtb_addr);
  platform_init(dtb);
  console_init(platform_uart_ops, platform_uart_base, platform_uart_clock);
  time_init();

  printk("Hello from MOOS!\n");
  printk("moosk: hart %lu, dtb at %p\n", hartid, (const void *)dtb_addr);
  if (!dtb)
    pr_warn("dtb: invalid, using built-in platform map\n");
  printk("moosk: model: %s\n", platform_model);
  printk("moosk: cpus: %u, ram: %u MiB\n", platform_ncpus,
         (uint32_t)(platform_ram_size >> 20));
  printk("moosk: timebase: %u Hz\n", platform_timebase_hz);
  printk("moosk: uart: %s @ 0x%lx (irq %u)\n", console_name(),
         platform_uart_base, platform_uart_irq);
  printk("moosk: clint: 0x%lx, plic: 0x%lx\n", platform_clint_base,
         platform_plic_base);
  printk("moosk: virtio-mmio devices: %u\n", platform_nvirtio);

  trap_init();
  trap_irq_register(platform_uart_irq, console_rx_isr);
  platform_plic_enable(platform_uart_irq);
  console_irq_enable();
  trap_irqs_enable();

  fs9p_auto_mount(dtb); /* if /chosen/moos,default-mount says so */

  shell_run();
}
