/* kernel/spin.cc — preemption self-test (shell `spin`). A task that never
 * yields (no syscall, no wait, no irq change) must still be preempted by the
 * timer tick, so a sibling task created just before the spin gets to run.
 * Without mid-run tick delivery the spinner owns the hart until its budget
 * expires, so the failure is a deterministic report, not a hang. */
#include <stdint.h>

#include "console.hh"
#include "hal.hh"
#include "sched.hh"
#include "shell.hh"
#include "time.hh"

namespace moos {
namespace {

constexpr unsigned SPIN_ROUNDS = 3;
/* ~20 ticks at the default 100 ms tick: even a loaded host preempts the
 * spinner many times before this expires, so the budget never decides */
constexpr uint32_t SPIN_BUDGET_MS = 2000;
/* flag polls between clock reads, so the loop body stays pure compute */
constexpr unsigned SPIN_POLL_STRIDE = 64;

/* how many sibling tasks have run: only a preemption of the spinner can
 * advance it */
uint32_t spin_siblings;

void spin_sibling(struct task *) {
  __atomic_add_fetch(&spin_siblings, 1u, __ATOMIC_ACQ_REL);
}

/* Burn cpu until `want` siblings ran or the budget expired; neither the
 * wait nor the wait-free stretch has a syscall or a yield, so only a timer
 * tick can switch this task away. */
bool spin_until(uint32_t want) {
  uint64_t deadline = hal::timer_now() + (uint64_t)hal::timer_freq() *
                                             SPIN_BUDGET_MS /
                                             (uint64_t)MSEC_PER_SEC;
  for (;;) {
    for (unsigned i = 0; i < SPIN_POLL_STRIDE; i++)
      if (__atomic_load_n(&spin_siblings, __ATOMIC_ACQUIRE) >= want)
        return true;
    if (hal::timer_now() >= deadline)
      return false;
  }
}

} // namespace

SHELL_CMD("preempt", "preemption self-test: spin without yielding",
          [](struct console *con, int, const moosk::strref *) -> int {
            __atomic_store_n(&spin_siblings, 0u, __ATOMIC_RELEASE);
            unsigned done = 0;
            for (unsigned round = 1; round <= SPIN_ROUNDS; round++) {
              if (task_create("spin-sibling", spin_sibling))
                break;
              if (!spin_until(round))
                break;
              done = round;
            }
            if (done == SPIN_ROUNDS) {
              sh_printf(con, "preempt: sibling task ran in %u/%u rounds\n",
                        done, SPIN_ROUNDS);
              return 0;
            }
            sh_printf(con,
                      "preempt: NO PREEMPTION, sibling ran in %u/%u rounds\n",
                      done, SPIN_ROUNDS);
            return 1;
          });

} /* namespace moos */
