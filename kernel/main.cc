/* moosk kernel entry. */
#include <stdint.h>

#include "console.h"
#include "drivers/virtio/vserial.h"
#include "dtb.h"
#include "earlycon.h"
#include "fs/9p/9p.h"
#include "mach.h"
#include "mm.h"
#include "platform.h"
#include "printk.h"
#include "sched.h"
#include "shell.h"
#include "time.h"
#include "trap.h"
using namespace moos::hal::virtio_serial;
using namespace moos;
using namespace moos::hal;

/* kernel task: mount the default 9p share, then run the boot shell */
static void shell_task(void *arg) {
  (void)arg;
  fs9p_auto_mount(dtb_root());
  shell_run(console_boot());
}

/* kernel task: probe the virtconsole port, run a second shell on it */
static void vserial_task(void *arg) {
  (void)arg;
  struct console *con = vserial_init();
  if (!con)
    return; /* no virtio-serial device in the dtb */
  shell_run(con);
}

extern "C" void kmain(unsigned long cpu, unsigned long dtb_addr) {
  /* OpenSBI/QEMU hands cpu/hartid and a dtb pointer at entry. */
  const struct dtb_node *dtb = dtb_parse((const void *)dtb_addr);
  earlycon_init(dtb);
  earlycon_puts("Hello from MOOS!\n"); /* pre-uart boot console */
  platform_init(dtb);
  console_init(platform_uart_ops, platform_uart_base, platform_uart_clock);

  /* free pages over RAM above the image (dtb stays reserved), then 1:1 MMU */
  if (dtb_addr)
    mm_add_reserved(dtb_addr, dtb_blob_size((const void *)dtb_addr));
  mm_page_init(platform_ram_base, platform_ram_size);
  mach_mmu_init(platform_ram_base, platform_ram_size);

  mach_init(); /* trap vectors + irq controller */
  time_init();

  printk("Hello from MOOS!\n");
  printk("moosk: cpu %lu, dtb at %p\n", cpu, (const void *)dtb_addr);
  if (!dtb)
    pr_warn("dtb: invalid, using built-in platform map\n");
  printk("moosk: model: %s\n", platform_model);
  printk("moosk: cpus: %u, ram: %u MiB\n", platform_ncpus,
         (uint32_t)(platform_ram_size >> 20));
  printk("moosk: timebase: %u Hz\n", mach_timer_freq());
  printk("moosk: uart: %s @ 0x%lx (irq %u)\n", console_name(),
         platform_uart_base, platform_uart_irq);
  printk("moosk: virtio devices: %u\n", platform_nvirtio);
  printk("moosk: mem: %lu free pages\n", mm_free_pages());

  trap_irq_register(platform_uart_irq, console_rx_isr);
  mach_irq_enable(platform_uart_irq);
  console_irq_enable();
  trap_irqs_enable();

  sched_init();
  task_create("shell", shell_task, NULL);

  // FIXME: Don't do this by default. This should be a config option and
  // flexible. Ideally I even want this to be configureable via something
  // akin of the linux kernel command line (which I think uses the DTB /chosen
  // bootargs node).
  task_create("shell2", vserial_task, NULL);

  sched_run(); /* never returns */
}
