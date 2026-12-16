/* moosk kernel entry. */
#include <stdint.h>

#include "config.hh"
#include "console.hh"
#include "dtb.hh"
#include "earlycon.hh"
#include "drivers/virtio/vblk.hh"
#include "drivers/virtio/vgpu.hh"
#include "drivers/virtio/vkbd.hh"
#include "fb.hh"
#include "drivers/virtio/vrng.hh"
#include "hal.hh"
#include "mm.hh"
#include "platform.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "smp.hh"
#include "time.hh"
#include "trap.hh"
#if MOOSK_CFG_DRIVERS_VSERIAL
#include "drivers/virtio/vserial.hh"
#endif
#if MOOSK_CFG_DRIVERS_NET
#include "drivers/virtio/vnet.hh"
#include "net.hh"
#endif

extern "C" void kmain(unsigned long cpu, unsigned long dtb_addr) {
  /* OpenSBI/QEMU hands cpu/hartid and a dtb pointer at entry. */
  const moos::dtb_node *dtb = moos::dtb_parse((const void *)dtb_addr);
  moos::earlycon_init(dtb);
  moos::earlycon_puts("Hello from MOOS!\n"); /* pre-uart boot console */
  moos::platform_init(dtb);
  moos::console_init(moos::platform_uart_ops, moos::platform_uart_base,
                     moos::platform_uart_clock);

  /* free pages over RAM above the image (dtb stays reserved), then 1:1 MMU */
  if (dtb_addr)
    moos::mm_add_reserved(dtb_addr,
                          moos::dtb_blob_size((const void *)dtb_addr));
  moos::mm_page_init(moos::platform_ram_base, moos::platform_ram_size);
  moos::hal::mmu_init(moos::platform_ram_base, moos::platform_ram_size);

  /* cpu index table from the dtb; MUST run before hal::init() — the
   * PLIC context is per hart (2*hartid+1) and kmain's a0 is the BOOT
   * hart id (not necessarily 0, e.g. QEMU -smp 4 boots on hart 2).
   * With the order reversed, hal::init() computed the context from
   * cpus[0].hartid == 0 (bss) and set the threshold on the WRONG
   * hart's context: the boot hart's own context stayed at OpenSBI's
   * disabled threshold 7 and no PLIC irq (uart rx!) ever reached it. */
  moos::smp_init_count((unsigned)cpu);

  moos::hal::init(); /* trap vectors + irq controller */
  moos::time_init();

  moos::printk("Hello from MOOS!\n");
  moos::printk("moosk: cpu %lu, dtb at %p\n", cpu, (const void *)dtb_addr);
  if (!dtb)
    pr_warn("dtb: invalid, using built-in platform map\n");
  moos::printk("moosk: model: %v\n", moos::platform_model.arg());
  moos::printk("moosk: cpus: %u, ram: %u MiB\n", moos::platform_ncpus,
               (uint32_t)(moos::platform_ram_size >> moos::hal::mib_shift));
  moos::printk("moosk: timebase: %u Hz\n", moos::hal::timer_freq());
  moos::printk("moosk: uart: %v @ 0x%lx (irq %u)\n", moos::console_name().arg(),
               moos::platform_uart_base, moos::platform_uart_irq);
  moos::printk("moosk: virtio devices: %u\n", moos::platform_nvirtio);
  moos::printk("moosk: mem: %lu free pages\n", moos::mm_free_pages());

  moos::trap_irq_register(moos::platform_uart_irq, moos::console_rx_isr);
  moos::hal::irq_enable(moos::platform_uart_irq);
  moos::console_irq_enable();
  moos::trap_irqs_enable();

  moos::sched_init();
#if MOOSK_CFG_DRIVERS_VRNG
  if (moos::hal::virtio_rng::vrng_init() == 0)
    moos::printk("moosk: virtio-rng up\n");
#endif
#if MOOSK_CFG_DRIVERS_VIRTIO_BLK
  if (moos::hal::virtio_blk::vblk_init() == 0)
    moos::printk("moosk: virtio-blk up\n");
#endif
#if MOOSK_CFG_DRIVERS_GPU
  if (moos::fb_init() == 0)
    moos::printk("moosk: framebuffer up\n");
#endif
#if MOOSK_CFG_DRIVERS_KBD
  if (moos::hal::virtio_kbd::vkbd_init() == 0)
    moos::printk("moosk: virtio-keyboard up\n");
#endif
#if MOOSK_CFG_DRIVERS_NET
  if (moos::hal::virtio_net::vnet_init() == 0) {
    moos::printk("moosk: virtio-net up\n");
    moos::net::net_init();
  }
#endif
  /* the kernel-space shells are plain tasks, created through the same
   * task machinery as everything else (their entry points live in
   * shell.cc; the boot shell's setup incl. /chosen/bootargs auto-run
   * happens inside the task) */
  moos::task_create("shell", moos::shell_boot_task);

  /* second shell on the virtio-serial console: config-gated (kernel.shell2
   * dhall flag, default off) */
#if MOOSK_CFG_KERNEL_SHELL2 && MOOSK_CFG_DRIVERS_VSERIAL
  /* probe before spawning: vserial_init is idempotent, and a task that
   * cannot serve anything must not be created at all */
  if (moos::hal::virtio_serial::vserial_init())
    moos::task_create("shell2", moos::shell_vserial_task);
#endif

  moos::smp_boot_secondaries(); /* rv64: SBI HSM hart_start for harts 1..n-1 */
  moos::sched_run();            /* never returns */
}
