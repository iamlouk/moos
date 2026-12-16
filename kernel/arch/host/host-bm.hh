/* host-bm.hh — the host runner's emulated QEMU-virt-style machine (helper
 * side, compiled into the moos-host CLI, NOT into the guest kernel). The
 * guest is the SAME aarch64 moosk kernel binary QEMU boots; the runner loads
 * it at a host-mappable base (macOS arm64 only allows MAP_FIXED at >= 1 TiB,
 * so the QEMU RAM base 0x40000000 is not mappable in-process) and applies the
 * load delta to the kernel's --emit-relocs sections, so the machine differs
 * from QEMU only in the synthesized DTB.
 *
 * Execution model: one pthread per emulated hart; a per-hart timer signal
 * (SIGPROF) is the timer IRQ / preemptive timeslice (handler = the IRQ vector
 * entry); cross-hart resched IPIs and device IRQs arrive via SIGUSR1.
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
/* QEMU virt RAM base: the kernel's load delta is measured from here (its
 * linker.ld .text starts at +2 MiB, so the image never sits at ram_base) */
#define HOSTBM_RAM_LINK_BASE 0x40000000UL
#define HOSTBM_GICD_BASE 0x08000000UL
#define HOSTBM_GICR_BASE 0x080a0000UL
#define HOSTBM_MAX_HARTS 8
#define HOSTBM_GICD_SIZE 0x10000UL
#define HOSTBM_GICR_STRIDE 0x20000UL /* per-hart redistributor frame */
/* GICD plus the redistributor frames of every hart, as one MMIO region */
#define HOSTBM_GICD_REGION_SIZE                                                \
  (HOSTBM_GICR_BASE - HOSTBM_GICD_BASE + HOSTBM_GICR_STRIDE * HOSTBM_MAX_HARTS)
#define HOSTBM_UART_BASE 0x09000000UL    /* pl011 (QEMU); unused in host mode */
#define HOSTBM_VIRTIO_BASE 0x0a000000UL  /* virtio-mmio slot 0 (9p option) */
#define HOSTBM_CONSOLE_BASE 0x0b000000UL /* moos,host-console */
#define HOSTBM_HOSTFS_BASE 0x0c000000UL  /* moos,hostfs */
/* the two paravirt devices share one page-sized register window */
#define HOSTDEV_REG_SIZE 0x1000UL
#define VIRTIO_MMIO_REG_SIZE 0x200UL
/* the low device window the machine keeps unmapped: GICD .. hostfs end */
#define HOSTBM_DEV_WINDOW_BASE HOSTBM_GICD_BASE
#define HOSTBM_DEV_WINDOW_END 0x10000000UL
/* PCIe ECAM: the guest probes it, no device answers in host mode */
#define HOSTBM_PCIE_ECAM_BASE 0x4000000000ULL
#define HOSTBM_PCIE_ECAM_SIZE 0x100000000ULL
#define HOSTBM_CONSOLE_IRQ 35u /* SPI 3 */
#define HOSTBM_VIRTIO_IRQ 48u  /* SPI 16 */
#define HOSTBM_TIMER_PPI 30u
#define HOSTBM_RESCHED_SGI 1u
#define HOSTBM_CNTFRQ 1000000000ULL /* 1 GHz: CNTPCT == host monotonic ns */

/* User VA window: the host has no MMU, so a guest user VA is an address in
 * this process and must be mapable here. macOS arm64 refuses anything below
 * its 4 GiB __PAGEZERO, so the window lives high; each image load gets its
 * own slot (one address space cannot hold two images at the same VAs). A
 * slot must cover the guest layout: code, stack top at +0x10000000 and the
 * anonymous mmap area up to +0x30000000 (kernel/syscall.cc). */
#define HOSTBM_USER_WINDOW_HINT 0x800000000UL /* 32 GiB, first probe try */
/* macOS reserves 4 GiB of __PAGEZERO per process: nothing below it maps */
#define HOSTBM_USER_MIN_BASE 0x100000000UL   /* 4 GiB */
#define HOSTBM_USER_SLOT_STRIDE 0x40000000UL /* 1 GiB per live image */
#define HOSTBM_USER_SLOTS 8u
#define HOSTBM_USER_WINDOW_SIZE                                                \
  (HOSTBM_USER_SLOT_STRIDE * (size_t)HOSTBM_USER_SLOTS)
#define HOSTBM_HOST_PAGE 0x4000UL  /* macOS arm64 page size (W^X granular) */
#define HOSTBM_GUEST_PAGE 0x1000UL /* moosk aarch64 page size */
/* tracked host pages: 16k * 16 KiB = 256 MiB of live user pages */
#define HOSTBM_USER_PAGES_MAX 16384u

/* mirrors moosk's kernel/mm.h MMU_PROT_* (the guest's prot flags) */
#define HOSTBM_PROT_R 0x1u
#define HOSTBM_PROT_W 0x2u
#define HOSTBM_PROT_X 0x4u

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
 * or the virtio-9p device (use_9p). guard_lo/guard_hi are the kernel's
 * trap-entry sp guard (symbols trap_sp_guard_begin/end): Darwin zeroes x18
 * when it resumes a thread from a signal, so the runner must never resume
 * inside that window — it restarts it instead. Blocks until the guest powers
 * off (PSCI SYSTEM_OFF); failures abort the runner rather than return. */
void moos_host_bm_boot(uintptr_t entry, const void *dtb, size_t dtb_len,
                       unsigned ncpus, int threaded, const char *share_dir,
                       size_t share_len, int use_9p, uintptr_t guard_lo,
                       uintptr_t guard_hi);
/* device models call this to raise an interrupt on a hart (delivered as a
 * pending intid + SIGUSR1) */
void moos_host_bm_raise_irq(unsigned hart, uint32_t intid);

/* The user VA window this process reserved for guest user pages: probed
 * once (a PROT_NONE reservation at the first hint macos does not relocate)
 * and then kept, so nothing else in the process can take the addresses the
 * guest will use. Returns 1 on success, 0 when no candidate worked. */
int moos_host_bm_user_window(uint64_t *base, uint64_t *size);

/* The host user-page backend, in the guest's moos::hal::user_page_ops
 * order; the runner stores it in the loaded kernel image's `user_pages`
 * before boot. */
struct hostbm_user_page_ops {
  uint64_t (*reserve_base)(void *as);
  int (*map)(void *as, uint64_t va, unsigned prot, void **kpage);
  int (*protect)(void *as, uint64_t va, unsigned prot);
  void (*unmap)(void *as, uint64_t va);
  void (*release)(void *as);
};
const struct hostbm_user_page_ops *moos_host_bm_user_pages(void);

#ifdef __cplusplus
}
#endif

#endif /* HOST_BM_HH */
