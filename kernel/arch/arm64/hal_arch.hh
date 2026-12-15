/* HAL — AArch64 (EL1) arch primitives (included from kernel/hal.h). */
#ifndef HAL_ARCH_H
#define HAL_ARCH_H

/* valid kernel-sp range for the trap-entry guard (set by mmu_init);
 * asm-visible, do not rename without updating trap_entry.S. */
extern uintptr_t kva_lo;
extern uintptr_t kva_hi;

#include <stdint.h>

namespace moos {
namespace hal {

/* ---- system registers ---- */
#define hal_sysreg_read(name)                                                  \
  ({                                                                           \
    uint64_t hal_v_;                                                           \
    __asm__ volatile("mrs %0, " #name : "=r"(hal_v_));                         \
    hal_v_;                                                                    \
  })
#define hal_sysreg_write(name, v)                                              \
  __asm__ volatile("msr " #name ", %0" : : "r"((uint64_t)(v)) : "memory")

/* mask all interrupts (D,A,I,F) */
static inline void hal_irq_disable(void) {
  __asm__ volatile("msr daifset, #0xf" ::: "memory");
}

/* unmask interrupts */
static inline void hal_irq_enable(void) {
  __asm__ volatile("msr daifclr, #2" ::: "memory"); /* IRQ */
}

/* true if IRQs are currently unmasked (DAIF.I == 0): lock discipline asserts */
static inline bool hal_irqs_enabled(void) {
  return !(hal_sysreg_read(daif) & (1u << 7));
}

/* save+mask (all four bits); restore puts DAIF back exactly */
static inline uint64_t hal_irq_save(void) {
  uint64_t d = hal_sysreg_read(daif);
  __asm__ volatile("msr daifset, #0xf" ::: "memory");
  return d;
}
static inline void hal_irq_restore(uint64_t d) { hal_sysreg_write(daif, d); }

/* wait for interrupt: lowest-power idle */
static inline void hal_idle(void) { __asm__ volatile("wfi"); }

/* spin-loop relax hint (yield): cuts the burn of short irq-off spins */
static inline void hal_cpu_relax(void) {
  __asm__ volatile("yield" ::: "memory");
}

/* full barrier + instruction sync, e.g. around MMIO and vector tables */
static inline void hal_fence_i(void) {
  __asm__ volatile("dsb sy\n isb" ::: "memory");
}

/* load/store ordering fence, e.g. before a virtqueue notify */
static inline void hal_fence_io(void) {
  __asm__ volatile("dsb sy" ::: "memory");
}

} /* namespace hal */
} /* namespace moos */
#endif /* HAL_ARCH_H */
