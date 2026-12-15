/* HAL — host arch primitives (included from kernel/hal.hh when building the
 * hosted core with -I kernel/arch/host). The host runner is single-threaded
 * and cooperative: "irqs" are a plain depth counter, the "per-cpu register"
 * is a global, and there is no real MMU — user VAs are host VAs (the host
 * glue maps them directly), so aspace ops are host mmaps at the user VA. */
#ifndef HAL_ARCH_H
#define HAL_ARCH_H

#include <stdint.h>

namespace moos {
namespace hal {

/* interrupt masking is a host-side counter: the hosted core never runs
 * concurrent interrupt handlers, the counter only models the discipline
 * (sched_lock with irqs enabled etc. stays a loud panic via the tripwires) */
extern unsigned host_irq_depth;

static inline void hal_irq_disable(void) { host_irq_depth++; }
static inline void hal_irq_enable(void) {
  if (host_irq_depth)
    host_irq_depth--;
}
static inline unsigned long hal_irq_save(void) {
  unsigned long d = host_irq_depth;
  host_irq_depth++;
  return d;
}
static inline void hal_irq_restore(unsigned long d) {
  host_irq_depth = (unsigned)d;
}
static inline bool hal_irqs_enabled(void) { return host_irq_depth == 0; }

/* panic path only (printk.cc): a kernel panic in the hosted core must be
 * LOUD and must not spin the host — abort after the earlycon line */
static inline void hal_idle(void) __attribute__((noreturn));
static inline void hal_idle(void) {
  __asm__ volatile("" ::: "memory");
  __builtin_trap();
}

/* single-threaded cooperative host: nothing to relax */
static inline void hal_cpu_relax(void) { __asm__ volatile("" ::: "memory"); }

static inline void hal_fence_i(void) { __asm__ volatile("" ::: "memory"); }
static inline void hal_fence_io(void) { __asm__ volatile("" ::: "memory"); }

/* Hosted page mapping: the host has no separate physical space, so a user
 * VA is mapped directly with a host mmap at that address and the "physical"
 * page pointer IS the VA (pa == va identity). Declared here (host-only
 * hal_arch) so kernel/elf.cc and kernel/syscall.cc can call it under
 * #ifdef MOOSK_HOSTED without touching the other arches. */
void *host_map_page(void *as, uintptr_t va, unsigned prot);
/* apply the recorded execute permission after the loader has written the
 * segment content (macOS enforces W^X: pages are mapped RW while being
 * filled, then flipped to R|X) */
void host_finish_exec(void *as);
/* pick a fresh per-guest-load base delta inside the hosted user window
 * (page-aligned, randomized), so nested/duplicate ELF guest loads in the
 * shared in-process address space don't remap each other's pages */
uint64_t host_next_load_delta(void);

} /* namespace hal */
} /* namespace moos */

#endif /* HAL_ARCH_H */
