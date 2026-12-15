/* HAL — x86_64 arch primitives (included from kernel/hal.h). */
#ifndef HAL_ARCH_H
#define HAL_ARCH_H

#include <stdint.h>

namespace moos {
namespace hal {

/* interrupt vectors (the handler table is keyed by these) */
inline constexpr unsigned vec_timer = 0x20; /* LAPIC timer (TSC-deadline) */
inline constexpr unsigned vec_ipi = 0x21;   /* LAPIC reschedule IPI (SMP) */
inline constexpr unsigned vec_ext = 0x30;   /* + gsi: IOAPIC lines 0..23 */
inline constexpr unsigned vec_syscall =
    0x80;                                 /* int $0x80 from user (IDT dpl 3) */
inline constexpr unsigned vec_msi = 0x81; /* MSI-X vectors for virtio-pci */
/* ---- port I/O ---- */
static inline uint8_t hal_in8(uint16_t port) {
  uint8_t v;
  __asm__ volatile("inb %w1, %b0" : "=a"(v) : "Nd"(port));
  return v;
}
static inline uint16_t hal_in16(uint16_t port) {
  uint16_t v;
  __asm__ volatile("inw %w1, %w0" : "=a"(v) : "Nd"(port));
  return v;
}
static inline uint32_t hal_in32(uint16_t port) {
  uint32_t v;
  __asm__ volatile("inl %w1, %0" : "=a"(v) : "Nd"(port));
  return v;
}
static inline void hal_out8(uint16_t port, uint8_t v) {
  __asm__ volatile("outb %b0, %w1" : : "a"(v), "Nd"(port));
}
static inline void hal_out16(uint16_t port, uint16_t v) {
  __asm__ volatile("outw %w0, %w1" : : "a"(v), "Nd"(port));
}
static inline void hal_out32(uint16_t port, uint32_t v) {
  __asm__ volatile("outl %0, %w1" : : "a"(v), "Nd"(port));
}

/* ---- CPU registers / instructions ---- */
static inline uint64_t hal_rdtsc(void) {
  uint32_t lo, hi;
  __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
  return ((uint64_t)hi << 32) | lo;
}
static inline uint64_t hal_msr_read(uint32_t msr) {
  uint32_t lo, hi;
  __asm__ volatile("rdmsr" : "=a"(lo), "=d"(hi) : "c"(msr));
  return ((uint64_t)hi << 32) | lo;
}
static inline void hal_msr_write(uint32_t msr, uint64_t v) {
  __asm__ volatile("wrmsr"
                   :
                   : "a"((uint32_t)v), "d"((uint32_t)(v >> 32)), "c"(msr));
}

/* mask all interrupts */
static inline void hal_irq_disable(void) { __asm__ volatile("cli"); }

/* unmask interrupts */
static inline void hal_irq_enable(void) { __asm__ volatile("sti"); }

/* true if interrupts are currently unmasked (EFLAGS.IF): lock asserts */
static inline bool hal_irqs_enabled(void) {
  unsigned long f;
  __asm__ volatile("pushfq; popq %0" : "=r"(f)::"memory");
  return f & (1UL << 9);
}

/* save+mask; hal_irq_restore puts IF back as it was */
static inline unsigned long hal_irq_save(void) {
  unsigned long f;
  __asm__ volatile("pushfq; popq %0; cli" : "=r"(f)::"memory");
  return f;
}
static inline void hal_irq_restore(unsigned long f) {
  if (f & (1UL << 9)) /* IF */
    __asm__ volatile("sti" ::: "memory");
}

/* wait for interrupt: lowest-power idle */
static inline void hal_idle(void) { __asm__ volatile("hlt"); }

/* spin-loop relax hint (pause): cuts the burn of short irq-off spins */
static inline void hal_cpu_relax(void) {
  __asm__ volatile("pause" ::: "memory");
}

/* full fence; x86 has a coherent icache, so code fences are data fences */
static inline void hal_fence_i(void) {
  __asm__ volatile("mfence" ::: "memory");
}
static inline void hal_fence_io(void) {
  __asm__ volatile("mfence" ::: "memory");
}

} /* namespace hal */
} /* namespace moos */
#endif /* HAL_ARCH_H */
