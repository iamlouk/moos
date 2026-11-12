/* moosk kernel entry. */
#include <stdint.h>

#include "config.hh"
#include "console.hh"
#include "dtb.hh"
#include "earlycon.hh"
#include "drivers/virtio/vblk.hh"
#include "drivers/virtio/vgpu.hh"
#include "drivers/virtio/vkbd.hh"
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
#if MOOSK_CFG_DRIVERS_P9
#include "fs/9p/9p.hh"
#endif
#if MOOSK_CFG_DRIVERS_VSERIAL
#include "drivers/virtio/vserial.hh"
#endif

/* kernel task: mount the default 9p share, then run the boot shell */
static void shell_task(struct moos::task *t) {
  /* seed this task's env config from the dhall `extra` key/value list */
  for (unsigned i = 0; i < MOOSK_CFG_EXTRA_N; i++)
    moos::task_env_set(t, moosk_cfg_extra[i][0], moosk_cfg_extra[i][1]);
#if MOOSK_CFG_DRIVERS_P9
  if (moos::cfg::drivers_p9)
    moos::fs9p_auto_mount(moos::dtb_root());
#endif
  /* /chosen/bootargs (QEMU -append): ';'-separated shell commands, pushed
   * into the boot console rx ring so the shell runs them as if typed */
  const char *bootargs = moos::dtb_bootargs();
  if (bootargs && *bootargs) {
    moos::printk("moosk: bootargs: %s\n", bootargs);
    struct moos::console *con = moos::console_boot();
    moos::hal::hal_irq_disable(); /* con_rx_push -> sched_wake_all needs irqs off */
    for (const char *p = bootargs; *p;) {
      const char *end = p;
      while (*end && *end != ';')
        end++;
      for (const char *c = p; c < end; c++)
        moos::con_rx_push(con, *c);
      moos::con_rx_push(con, '\n');
      p = *end ? end + 1 : end;
    }
    moos::hal::hal_irq_enable();
  }
  moos::shell_run(moos::console_boot());
}

#if MOOSK_CFG_KERNEL_SHELL2 && MOOSK_CFG_DRIVERS_VSERIAL
/* kernel task: probe the virtconsole port, run a second shell on it */
static void vserial_task(struct moos::task *t) {
  (void)t;
  struct moos::console *con = moos::hal::virtio_serial::vserial_init();
  if (!con)
    return; /* no virtio-serial device in the dtb */
  moos::shell_run(con);
}
#endif

extern "C" void kmain(unsigned long cpu, unsigned long dtb_addr) {
  /* OpenSBI/QEMU hands cpu/hartid and a dtb pointer at entry. */
  const moos::dtb_node *dtb = moos::dtb_parse((const void *)dtb_addr);
  moos::earlycon_init(dtb);
  moos::earlycon_puts("Hello from MOOS!\n"); /* pre-uart boot console */
  moos::platform_init(dtb);
  moos::console_init(moos::platform_uart_ops, moos::platform_uart_base, moos::platform_uart_clock);

  /* free pages over RAM above the image (dtb stays reserved), then 1:1 MMU */
  if (dtb_addr)
    moos::mm_add_reserved(dtb_addr, moos::dtb_blob_size((const void *)dtb_addr));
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
  moos::printk("moosk: model: %s\n", moos::platform_model);
  moos::printk("moosk: cpus: %u, ram: %u MiB\n", moos::platform_ncpus,
         (uint32_t)(moos::platform_ram_size >> 20));
  moos::printk("moosk: timebase: %u Hz\n", moos::hal::timer_freq());
  moos::printk("moosk: uart: %s @ 0x%lx (irq %u)\n", moos::console_name(),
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
  if (moos::hal::virtio_gpu::vgpu_init() == 0)
    moos::printk("moosk: virtio-gpu up\n");
#endif
#if MOOSK_CFG_DRIVERS_KBD
  if (moos::hal::virtio_kbd::vkbd_init() == 0)
    moos::printk("moosk: virtio-keyboard up\n");
#endif
  moos::task_create("shell", shell_task);

  /* second shell on the virtio-serial console: config-gated (kernel.shell2
   * dhall flag, default off); dtb /chosen bootargs auto-run lives in
   * shell_task above */
#if MOOSK_CFG_KERNEL_SHELL2 && MOOSK_CFG_DRIVERS_VSERIAL
  moos::task_create("shell2", vserial_task);
#endif

  moos::smp_boot_secondaries(); /* rv64: SBI HSM hart_start for harts 1..n-1 */
  moos::sched_run(); /* never returns */
}
