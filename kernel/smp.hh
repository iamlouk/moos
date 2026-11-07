/* SMP: per-cpu state. One struct per cpu; arches find theirs via a
 * dedicated per-cpu register (rv64: tp, arm64: tpidr_el1) or a stub
 * returning &cpus[0] on single-cpu arches (x86_64).
 *
 * LAYOUT IS ASM-VISIBLE on rv64: trap_entry.S reads .kstack_top at
 * offset 8, and task_switch receives the per_cpu pointer as its 4th
 * argument. Keep the first fields in this order. */
#ifndef SMP_HH
#define SMP_HH

#include <stdint.h>

namespace moos {

struct task;

enum { SMP_MAX_CPUS = 4 };

struct per_cpu {
  struct task *current; /* offset 0: task running on this cpu */
  void *kstack_top;     /* offset 8: its kernel stack top (asm-visible) */
  struct task *idle;    /* this cpu's idle task (never on the ready list) */
  unsigned id;          /* this cpu's 0-based index */
  unsigned hartid;      /* physical hart id (SBI/PLI C; == id on other arches) */
};

/* asm-visible (start.S/percpu.S): C linkage so the symbol is `cpus` */
extern "C" {
extern struct per_cpu cpus[SMP_MAX_CPUS];
}

/* C view of the current cpu's struct (arch per-cpu register on rv64,
 * &cpus[0] stub elsewhere). C linkage: defined in asm on rv64. */
extern "C" struct per_cpu *this_cpu(void);

/* secondary cpu bring-up (arch side); no-op when there is only one */
void smp_boot_secondaries(void);
/* C entry for a secondary cpu (arch asm sets the per-cpu register +
 * stack first); creates the per-cpu idle task and enters the scheduler.
 * C linkage: called from asm. */
extern "C" void smp_secondary_main(unsigned cpu);

unsigned smp_ncpus(void);
/* cpu index <-> physical hart id; the boot hart is cpu 0 whatever its
 * hart id is (QEMU/OpenSBI pick e.g. hart 1 as boot hart with -smp 2) */
unsigned smp_cpu_hart(unsigned cpu);
/* online mask: cpu 0 is online from smp_init_count, secondaries set
 * their bit when smp_secondary_main runs */
bool smp_cpu_online(unsigned cpu);
void smp_cpu_set_online(unsigned cpu);
/* enumerate dtb cpus, map them to indices (boot_hart -> 0), size the
 * cpus[] table. Must run before hal::init() (PLIC context is per hart). */
void smp_init_count(unsigned boot_hart);

} /* namespace moos */

#endif /* SMP_HH */
