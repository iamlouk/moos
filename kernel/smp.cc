/* SMP core: the per-cpu table and secondary-cpu entry. Bring-up and
 * IPIs are arch side (hal/mach): rv64 uses SBI HSM, arm64 PSCI CPU_ON,
 * x86_64 is a single-cpu stub for now. */
#include <stdint.h>

#include "dtb.hh"
#include "hal.hh"
#include "platform.hh"
#include "printk.hh"
#include "sched.hh"
#include "smp.hh"
namespace moos {

struct per_cpu cpus[SMP_MAX_CPUS];
/* percpu.S indexes cpus with a 32-byte stride */
static_assert(sizeof(struct per_cpu) == 32, "per_cpu layout is asm-visible");

static unsigned ncpus = 1;
static unsigned online_mask = 1; /* cpu 0 (the boot cpu) is always online */
static unsigned cpu_hart[SMP_MAX_CPUS]; /* cpu index -> hart id */

unsigned smp_ncpus(void) { return ncpus; }
unsigned smp_cpu_hart(unsigned cpu) {
  return cpu < SMP_MAX_CPUS ? cpu_hart[cpu] : cpu_hart[0];
}
bool smp_cpu_online(unsigned cpu) {
  return cpu < SMP_MAX_CPUS && (online_mask >> cpu) & 1u;
}
void smp_cpu_set_online(unsigned cpu) {
  if (cpu < SMP_MAX_CPUS)
    online_mask |= 1u << cpu;
}

void smp_init_count(unsigned boot_hart) {
  /* enumerate the dtb cpu nodes (reg = hart id) in order; cpu index 0
   * is the BOOT hart (start.S parked it on &cpus[0]), the rest keep
   * dtb order */
  unsigned harts[SMP_MAX_CPUS];
  unsigned found = 0;
  const dtb_node *cn = dtb_get_child(dtb_root(), "cpus");
  if (cn)
    for (const dtb_node *c = cn->child; c; c = c->sibling) {
      const dtb_prop *reg = dtb_get_prop(c, "reg");
      if (!reg || found >= SMP_MAX_CPUS)
        continue; /* skip cpu-map and friends */
      harts[found++] = dtb_prop_u32(reg, 0);
    }
  cpu_hart[0] = boot_hart;
  unsigned n = 1;
  for (unsigned i = 0; i < found && n < SMP_MAX_CPUS; i++)
    if (harts[i] != boot_hart)
      cpu_hart[n++] = harts[i];
  ncpus = n;
  for (unsigned i = 0; i < n; i++) {
    cpus[i].id = i;
    cpus[i].hartid = cpu_hart[i];
  }
}

void smp_boot_secondaries(void) {
  /* arch hook (rv64: SBI HSM hart_start); stub elsewhere */
  hal::mach_smp_boot_secondaries(ncpus);
}

void smp_secondary_main(unsigned cpu) {
  /* TRIPWIRE (permanent): the arch entry must have parked the per-cpu
   * register on &cpus[cpu]. If it did not, this hart reads and writes
   * ANOTHER cpu's per_cpu (current/idle/kstack_top) and every per-task
   * decision silently acts on the wrong task. */
  if (this_cpu()->id != cpu)
    panic("smp: cpu %u started with per-cpu id %u (per-cpu reg not set)\n", cpu,
          this_cpu()->id);
  smp_cpu_set_online(cpu);
  hal::init();            /* stvec/sie are per-hart */
  hal::irqs_enable();     /* sstatus.SIE + SIE bits are PER-HART: without this
                           * the secondary never takes ticks/IPIs, stays dead,
                           * and any task it picked never runs again */
  sched_secondary_init(); /* per-cpu idle task */
  pr_info("moosk: cpu %u online\n", cpu);
  sched_run(); /* never returns */
  __builtin_unreachable();
}

} /* namespace moos */
