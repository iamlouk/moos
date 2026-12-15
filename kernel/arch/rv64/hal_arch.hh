/* HAL — RV64G arch primitives (included from kernel/hal.h). */
#ifndef HAL_ARCH_H
#define HAL_ARCH_H
#include <stdint.h>

namespace moos {
namespace hal {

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
#define SSTATUS_FS_OFF (0UL << 13)
#define SSTATUS_FS_INITIAL (1UL << 13) /* FS field [14:13]: 01 = Initial */
#define SSTATUS_FS_MASK (3UL << 13)
#define SIE_SSIE (1UL << 1)
#define SIE_STIE (1UL << 5)
#define SIE_SEIE (1UL << 9)

/* mask all interrupts */
static inline void hal_irq_disable(void) {
  hal_csr_clear(sstatus, SSTATUS_SIE);
}

/* unmask interrupts */
static inline void hal_irq_enable(void) { hal_csr_set(sstatus, SSTATUS_SIE); }

/* true if interrupts are currently unmasked (asserts/lock discipline) */
static inline bool hal_irqs_enabled(void) {
  return hal_csr_read(sstatus) & SSTATUS_SIE;
}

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

/* spin-loop relax hint: no zihintpause in our -march, so just a compiler
 * barrier — the spin loops here are short irq-off windows regardless */
static inline void hal_cpu_relax(void) { __asm__ volatile("" ::: "memory"); }

/* full memory + io fence, e.g. after writing code */
static inline void hal_fence_i(void) { __asm__ volatile("fence iorw, iorw"); }

/* load/store ordering fence, e.g. before a virtqueue notify */
static inline void hal_fence_io(void) {
  __asm__ volatile("fence rw, rw" ::: "memory");
}

} /* namespace hal */
} /* namespace moos */
#endif /* HAL_ARCH_H */
