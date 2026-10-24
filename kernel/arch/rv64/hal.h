/* HAL — RV64G only. MMIO access + CPU-level primitives. */
#ifndef HAL_H
#define HAL_H

#include <stdint.h>

static inline uint8_t  hal_read8(uintptr_t a)  { return *(volatile uint8_t  *)a; }
static inline uint16_t hal_read16(uintptr_t a) { return *(volatile uint16_t *)a; }
static inline uint32_t hal_read32(uintptr_t a) { return *(volatile uint32_t *)a; }
static inline uint64_t hal_read64(uintptr_t a) { return *(volatile uint64_t *)a; }

static inline void hal_write8(uintptr_t a, uint8_t v)  { *(volatile uint8_t  *)a = v; }
static inline void hal_write16(uintptr_t a, uint16_t v) { *(volatile uint16_t *)a = v; }
static inline void hal_write32(uintptr_t a, uint32_t v) { *(volatile uint32_t *)a = v; }
static inline void hal_write64(uintptr_t a, uint64_t v) { *(volatile uint64_t *)a = v; }

/* wait for interrupt: lowest-power idle */
static inline void hal_idle(void) { __asm volatile("wfi"); }

/* full memory + io fence, e.g. after writing code */
static inline void hal_fence_i(void) { __asm volatile("fence iorw, iorw"); }

#endif /* HAL_H */
