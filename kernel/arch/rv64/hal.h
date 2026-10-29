/* HAL — RV64G only. MMIO access + CPU/CSR primitives. */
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

/* ---- CSR access ---- */
#define hal_csr_read(csr)                                                      \
  ({                                                                           \
    unsigned long __v;                                                         \
    __asm__ volatile("csrr %0, " #csr : "=r"(__v));                            \
    __v;                                                                       \
  })
#define hal_csr_write(csr, v)                                                  \
  __asm__ volatile("csrw " #csr ", %0" : : "r"(v) : "memory")
#define hal_csr_set(csr, v)                                                    \
  __asm__ volatile("csrs " #csr ", %0" : : "r"(v) : "memory")
#define hal_csr_clear(csr, v)                                                  \
  __asm__ volatile("csrc " #csr ", %0" : : "r"(v) : "memory")

/* sstatus / sie bits */
#define SSTATUS_SIE (1UL << 1)
#define SSTATUS_SPIE (1UL << 5)
#define SSTATUS_SPP (1UL << 8)
#define SSTATUS_SUM (1UL << 18)
#define SIE_SSIE (1UL << 1)
#define SIE_STIE (1UL << 5)
#define SIE_SEIE (1UL << 9)

/* mask all interrupts */
static inline void hal_irq_disable(void) {
  hal_csr_clear(sstatus, SSTATUS_SIE);
}

/* unmask interrupts */
static inline void hal_irq_enable(void) { hal_csr_set(sstatus, SSTATUS_SIE); }

/* save+mask; hal_irq_restore puts the SIE bit back as it was */
static inline unsigned long hal_irq_save(void) {
  unsigned long s = hal_csr_read(sstatus);
  hal_irq_disable();
  return s;
}
static inline void hal_irq_restore(unsigned long s) {
  if (s & SSTATUS_SIE)
    hal_irq_enable();
}

/* wait for interrupt: lowest-power idle */
static inline void hal_idle(void) { __asm__ volatile("wfi"); }

/* full memory + io fence, e.g. after writing code */
static inline void hal_fence_i(void) { __asm__ volatile("fence iorw, iorw"); }

/* load/store ordering fence, e.g. before a virtqueue notify */
static inline void hal_fence_io(void) {
  __asm__ volatile("fence rw, rw" ::: "memory");
}


} /* namespace hal */
} /* namespace moos */
#endif /* HAL_H */
