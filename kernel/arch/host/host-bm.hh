/* host-bm.hh — the host runner's emulated QEMU-virt-style machine (helper
 * side, compiled into the moos-host CLI, NOT into the guest kernel). The
 * guest is the SAME aarch64 moosk kernel binary QEMU boots; the runner loads it
 * at a host-mappable base (macOS arm64 only allows MAP_FIXED at >= 1 TiB, so
 * the QEMU link base 0x40200000 is not mappable in-process — the runner maps
 * RAM at HOSTBM_RAM_BASE and applies the load delta via the kernel's
 * --emit-relocs sections) and differs from QEMU only in the synthesized DTB.
 *
 * Execution model: one pthread per emulated hart; a per-hart timer signal
 * (SIGPROF) is the timer IRQ / preemptive timeslice (handler = the IRQ vector
 * entry); cross-hart resched IPIs and device IRQs arrive via SIGUSR1; the
 * generic host_trapframe is the register context saved on preemption.
 * EL1 system registers and privileged instructions trap to the host (SIGILL)
 * and are emulated; device MMIO pages stay unmapped so accesses fault
 * (SIGSEGV) into the device models. */
#ifndef HOST_BM_HH
#define HOST_BM_HH

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* emulated machine geometry (QEMU virt device addresses stay low and
 * unmapped on the host -> SIGSEGV -> emulated; RAM lives at a host-mappable
 * high base) */
#define HOSTBM_RAM_BASE 0x10000000000UL /* 1 TiB */
#define HOSTBM_RAM_SIZE (128UL << 20)
#define HOSTBM_KERNEL_LINK_BASE 0x40200000UL /* aarch64 linker.ld base */
#define HOSTBM_GICD_BASE 0x08000000UL
#define HOSTBM_GICR_BASE 0x080a0000UL
#define HOSTBM_UART_BASE 0x09000000UL   /* pl011 (QEMU); unused in host mode */
#define HOSTBM_VIRTIO_BASE 0x0a000000UL /* virtio-mmio slot 0 (9p option) */
#define HOSTBM_CONSOLE_BASE 0x0b000000UL /* moos,host-console */
#define HOSTBM_HOSTFS_BASE 0x0c000000UL   /* moos,hostfs */
#define HOSTBM_CONSOLE_IRQ 35u           /* SPI 3 */
#define HOSTBM_VIRTIO_IRQ 48u             /* SPI 16 */
#define HOSTBM_TIMER_PPI 30u
#define HOSTBM_RESCHED_SGI 1u
#define HOSTBM_CNTFRQ 1000000000ULL /* 1 GHz: CNTPCT == host monotonic ns */

/* machine constants for the CLI's synthesized DTB */
struct hostbm_machine {
  uint64_t ram_base;
  uint64_t ram_size;
  uint64_t gicd_base, gicr_base, console_base, hostfs_base, virtio_base;
  uint32_t console_irq, virtio_irq;
  uint64_t ram_link_base; /* QEMU-virt RAM base the kernel is linked at */
};
struct hostbm_machine moos_host_bm_machine(void);

/* map the emulated RAM at HOSTBM_RAM_BASE (RW; the caller then loads the
 * kernel segments and flips text to R|X). Returns the base or 0 on error. */
uintptr_t moos_host_bm_map_ram(void);

/* Boot the loaded kernel image: spawn one pthread per emulated hart (or run
 * a single hart on the calling thread when threaded == 0), each entering
 * `entry` with x0 = dtb (hart 0) / the PSCI context (secondaries, started by
 * the emulated PSCI CPU_ON). share_dir backs the hostfs device (default FS)
 * or the virtio-9p device (use_9p). Blocks until the guest powers off
 * (PSCI SYSTEM_OFF); returns the guest exit code. */
int moos_host_bm_boot(uintptr_t entry, const void *dtb, size_t dtb_len,
                      unsigned ncpus, int threaded, const char *share_dir,
                      size_t share_len, int use_9p);

/* device models call this to raise an interrupt on a hart (delivered as a
 * pending intid + SIGUSR1) */
void moos_host_bm_raise_irq(unsigned hart, uint32_t intid);

#ifdef __cplusplus
}
#endif

#endif /* HOST_BM_HH */
