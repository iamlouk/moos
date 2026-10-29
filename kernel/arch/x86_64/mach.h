/* x86_64 machine glue: LAPIC, IOAPIC, TSC-deadline timer, ACPI poweroff. */
#ifndef MACH_H
#define MACH_H

#include <stdint.h>

#include "dtb.h"
#include "moosk/attrs.h"

struct trapframe;

#ifdef __cplusplus
namespace moos {
namespace hal {
extern "C" {
#endif

/* interrupt vectors (the handler table is keyed by these) */
inline constexpr unsigned vec_timer = 0x20;   /* LAPIC timer (TSC-deadline) */
inline constexpr unsigned vec_ext = 0x30;     /* + gsi: IOAPIC lines 0..23 */
inline constexpr unsigned vec_syscall = 0x80; /* int $0x80 from user (IDT dpl 3) */
inline constexpr unsigned vec_msi = 0x81;     /* MSI-X vectors for virtio-pci */

/* arch page geometry (the only place the size is defined) */
inline constexpr unsigned long page_shift = 12;
inline constexpr unsigned long page_size = 1UL << page_shift;
inline constexpr unsigned long page_mask = page_size - 1;



void init(void);
void mmu_init(uintptr_t ram_base, unsigned long ram_size);

/* per-task user address spaces (kernel 1:1 map always shared) */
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
void timer_arm(uint64_t delta_tb); /* schedule a timer irq */
void timer_irq_enable(void);       /* unmask timer irqs */
void poweroff(void);

#ifdef __cplusplus
} /* extern "C" */
} /* namespace hal */
} /* namespace moos */
#endif

#endif /* MACH_H */
