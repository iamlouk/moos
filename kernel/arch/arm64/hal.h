/* HAL — AArch64 (EL1). MMIO access + system register primitives. */
#ifndef HAL_H
#define HAL_H
namespace moos {
namespace hal {

#include <stdint.h>

/* ---- MMIO ---- */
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

/* save+mask (all four bits); restore puts DAIF back exactly */
static inline uint64_t hal_irq_save(void) {
  uint64_t d = hal_sysreg_read(daif);
  __asm__ volatile("msr daifset, #0xf" ::: "memory");
  return d;
}
static inline void hal_irq_restore(uint64_t d) { hal_sysreg_write(daif, d); }

/* wait for interrupt: lowest-power idle */
static inline void hal_idle(void) { __asm__ volatile("wfi"); }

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
#endif /* HAL_H */
