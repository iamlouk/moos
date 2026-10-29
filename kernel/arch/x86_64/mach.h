/* x86_64 machine glue: LAPIC, IOAPIC, TSC-deadline timer, ACPI poweroff. */
#ifndef MACH_H
#define MACH_H

/* arch page geometry (the only place the size is defined) */
#define MACH_PAGE_SHIFT 12
#define MACH_PAGE_SIZE (1UL << MACH_PAGE_SHIFT)
#define MACH_PAGE_MASK (MACH_PAGE_SIZE - 1)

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
#define MACH_VEC_TIMER 0x20   /* LAPIC timer (TSC-deadline) */
#define MACH_VEC_EXT 0x30     /* + gsi: IOAPIC lines 0..23 */
#define MACH_VEC_SYSCALL 0x80 /* int $0x80 from user (IDT dpl 3) */
#define MACH_VEC_MSI 0x81     /* MSI-X vectors for virtio-pci devices */

void mach_init(void);
void mach_mmu_init(uintptr_t ram_base, unsigned long ram_size);

/* per-task user address spaces (kernel 1:1 map always shared) */
void *mach_aspace_create(void) MOOSK_MALLOC;
int mach_aspace_map(void *as, uintptr_t va, uintptr_t pa,
                    unsigned prot);   /* 4 KiB, prot per kernel/mm.h */
void mach_aspace_switch(void *as);    /* NULL = kernel root */
uintptr_t mach_aspace_root(void *as); /* root table ptr for task_switch */
void mach_aspace_destroy(void *as) MOOSK_TAKES(1);
void mach_user_tf_init(struct trapframe *tf, uintptr_t entry, uintptr_t sp,
                       unsigned long a0, unsigned long a1);
void mach_user_ret(struct trapframe *tf) __attribute__((noreturn));

void mach_irqs_enable(void);
void mach_irq_enable(uint32_t irq);
uint32_t mach_irq_claim(void);
void mach_irq_complete(uint32_t irq);
uint32_t mach_irq_parse(const struct dtb_prop *p);
uint64_t mach_timer_now(void);
uint32_t mach_timer_freq(void);
void mach_timer_arm(uint64_t delta_tb); /* schedule a timer irq */
void mach_timer_irq_enable(void);       /* unmask timer irqs */
void mach_poweroff(void);

#ifdef __cplusplus
} /* extern "C" */
} /* namespace hal */
} /* namespace moos */
#endif

#endif /* MACH_H */
