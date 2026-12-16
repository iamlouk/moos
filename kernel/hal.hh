/* HAL — common interface. One header for all architectures: shared
 * primitives (MMIO) plus the arch-implemented kernel interface (aspace,
 * irqs, timer, poweroff). Arch-specific inline asm lives in
 * arch/$(ARCH)/hal_arch.hh, included at the bottom; kernel code should
 * include only this header, never arch headers directly. */
#ifndef HAL_H
#define HAL_H

#include <stdint.h>

#include "dtb.hh"
#include "moosk/attrs.hh"

struct trapframe;

namespace moos {
namespace hal {

static inline uint8_t hal_read8(uintptr_t a) { return *(volatile uint8_t *)a; }
static inline uint16_t hal_read16(uintptr_t a) {
  return *(volatile uint16_t *)a;
}
static inline uint32_t hal_read32(uintptr_t a) {
  return *(volatile uint32_t *)a;
}
static inline uint64_t hal_read64(uintptr_t a) {
  return *(volatile uint64_t *)a;
}

static inline void hal_write8(uintptr_t a, uint8_t v) {
  *(volatile uint8_t *)a = v;
}
static inline void hal_write16(uintptr_t a, uint16_t v) {
  *(volatile uint16_t *)a = v;
}
static inline void hal_write32(uintptr_t a, uint32_t v) {
  *(volatile uint32_t *)a = v;
}
static inline void hal_write64(uintptr_t a, uint64_t v) {
  *(volatile uint64_t *)a = v;
}

/* arch page geometry (the only place the size is defined) */
#ifdef MOOSK_HOSTED
/* host runner: the host page size (macOS arm64 = 16 KiB); MAP_FIXED
 * mappings must be host-page aligned */
inline constexpr unsigned long page_shift = 14;
#else
inline constexpr unsigned long page_shift = 12;
#endif
inline constexpr unsigned long page_size = 1UL << page_shift;
inline constexpr unsigned long page_mask = page_size - 1;
inline constexpr unsigned long mib_shift = 20;

extern "C" {

void init(void);
void mmu_init(uintptr_t ram_base, unsigned long ram_size);

/* per-task user address spaces (kernel 1:1 map always shared) */
void *aspace_create(void) MOOSK_MALLOC;
int aspace_map(void *as, uintptr_t va, uintptr_t pa,
               unsigned prot); /* 4 KiB, prot per kernel/mm.h */
/* change permissions of the kernel's own 1:1 RAM map for [pa, pa+len).
 * 2 MiB granularity (the kernel RAM leaf size on rv64/arm64). Used for
 * the W^X jit exec pool: pages are copied while RW, then flipped R|X. */
int mmu_kprotect(uintptr_t pa, size_t len, unsigned prot);
void aspace_switch(void *as); /* NULL = kernel root */
uintptr_t
aspace_root(void *as); /* value task_switch loads into the address-space CSR:
                          rv64 = full satp word (MODE|ASID|root), arm64/x86_64 =
                          root table pointer */
/* unmap one 4 KiB user page; *pa_out (optional) gets the physical page
 * so the caller can free it. Used to roll back partial mappings. */
int aspace_unmap(void *as, uintptr_t va, uintptr_t *pa_out);
void aspace_destroy(void *as) MOOSK_TAKES(1);

/* User pages: the MMU backend (kernel/mm.cc) allocates a page and maps it;
 * a platform without an MMU maps the user VA itself, so it installs its own
 * table here (the host runner does: a user VA is a host address there, and
 * only the host process can mmap it). prot per kernel/mm.h. */
struct user_page_ops {
  /* Placement base for one image load; 0 = the platform's window base. */
  uintptr_t (*reserve_base)(void *as);
  /* Map a fresh zeroed page at va; *kpage gets a kernel-writable pointer to
   * its content (the physical page, or va itself when there is no MMU). */
  int (*map)(void *as, uintptr_t va, unsigned prot, void **kpage);
  /* Apply the page's final permissions (the loader writes through *kpage
   * first, so map() always grants write access). */
  int (*protect)(void *as, uintptr_t va, unsigned prot);
  void (*unmap)(void *as, uintptr_t va);
  /* Drop every page of as (task exit / failed load); its base is reusable. */
  void (*release)(void *as);
};
extern const struct user_page_ops *user_pages;

/* install a user_page_ops table (a platform without an MMU calls this at
 * boot, before the first task exists) */
void user_pages_install(const struct user_page_ops *ops);

void user_tf_init(struct trapframe *tf, uintptr_t entry, uintptr_t sp,
                  unsigned long a0, unsigned long a1);
void user_ret(struct trapframe *tf) __attribute__((noreturn));

void irqs_enable(void);
void irq_enable(uint32_t irq);
uint32_t irq_claim(void);
void irq_complete(uint32_t irq);
uint32_t irq_parse(const struct dtb_prop *p);
uint64_t timer_now(void);
uint32_t timer_freq(void);
void timer_arm(uint64_t delta); /* schedule a timer irq */
void timer_irq_enable(void);    /* unmask timer irqs */
void poweroff(void);

/* SMP (rv64: SBI HSM, arm64: PSCI; x86_64: stubs): start harts
 * 1..ncpus-1 and poke a cpu with a reschedule IPI */
void mach_smp_boot_secondaries(unsigned ncpus);
void mach_ipi_resched(unsigned cpu);

} /* extern "C" */

} /* namespace hal */
} /* namespace moos */

/* arch-specific inline primitives: hal_irq_disable/enable/save/restore,
 * hal_idle, hal_cpu_relax, hal_fence_i/io, arch register access
 * (same moos::hal ns) */
#include "hal_arch.hh"

#endif /* HAL_H */
