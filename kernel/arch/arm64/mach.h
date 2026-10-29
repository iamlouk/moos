/* arm64 machine glue: GICv2, generic timer, PSCI poweroff. */
#ifndef MACH_H
#define MACH_H

/* valid kernel-sp range for the trap-entry guard (set by mmu_init);
 * asm-visible, do not rename without updating trap_entry.S. */
extern uintptr_t kva_lo;
extern uintptr_t kva_hi;

#include <stdint.h>

#include "dtb.h"
#include "moosk/attrs.h"

struct trapframe;

#ifdef __cplusplus
namespace moos {
namespace hal {
extern "C" {
#endif

/* arch page geometry (the only place the size is defined) */
inline constexpr unsigned long page_shift = 12;
inline constexpr unsigned long page_size = 1UL << page_shift;
inline constexpr unsigned long page_mask = page_size - 1;


void init(void);
void mmu_init(uintptr_t ram_base, unsigned long ram_size);

/* per-task user address spaces (kernel 1:1 map always shared, EL1-only) */
void *aspace_create(void) MOOSK_MALLOC;
int aspace_map(void *as, uintptr_t va, uintptr_t pa,
                    unsigned prot);   /* 4 KiB, prot per kernel/mm.h */
void aspace_switch(void *as);    /* NULL = kernel root */
uintptr_t aspace_root(void *as); /* root table ptr for task_switch */
void aspace_destroy(void *as) MOOSK_TAKES(1);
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
void timer_arm(uint64_t delta_ticks); /* schedule a timer irq */
void timer_irq_enable(void);          /* unmask timer irqs */
void poweroff(void);

#ifdef __cplusplus
} /* extern "C" */
} /* namespace hal */
} /* namespace moos */
#endif

#endif /* MACH_H */
