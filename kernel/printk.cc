#include <stdarg.h>
#include <stdint.h>

#include "console.hh"
#include "earlycon.hh"
#include "hal.hh"
#include "moosk/printf.hh"
#include "printk.hh"
#include "sched.hh"
#include "smp.hh"
#include "shell.hh"
#include "trap.hh"
#include "util.hh"
namespace moos {

#ifndef MOOSK_DEBUG
#define MOOSK_DEBUG 0
#endif

bool moosk_debug = MOOSK_DEBUG;

static void con_emit(void *oarg, char c) {
  (void)oarg;
  console_putc(c);
}

/* channel-agnostic format entry (shell, other consoles) */
void vprintf_out(printk_emit_fn out, void *oarg, const char *fmt, va_list ap) {
  moosk_vprintf(out, oarg, fmt, ap);
}

void printk(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  struct console *con = console_boot();
  /* no tx lock from IRQ context (an ISR cannot sleep); a rare garbled
   * kernel line beats a deadlocked panic path. A SYSCALL trap is a
   * normal task context and CAN sleep, so it takes the lock — without
   * it a user task's debug line interleaves with the shell's output on
   * another hart (breaks the lit tests under -smp > 1). */
  bool lock = sched_started() && !trap_in_irq();
  if (lock)
    con_tx_lock(con);
  else
    /* atomic: the unlocked path runs in IRQ context on EVERY hart, so
     * two harts can bump this concurrently — a plain ++/-- can lose an
     * update and silently disable the putc tripwire */
    __atomic_fetch_add(&con->nolock_depth, 1, __ATOMIC_ACQ_REL);
  moosk_vprintf(con_emit, NULL, fmt, ap);
  if (lock)
    con_tx_unlock(con);
  else
    __atomic_fetch_sub(&con->nolock_depth, 1, __ATOMIC_ACQ_REL);
  va_end(ap);
}

void panic(const char *fmt, ...) {
  va_list ap;

  /* emit through the ARCH EARLY CONSOLE ONLY (SBI putchar / raw uart):
   * the regular console path takes locks and sleeps (con_tx_lock ->
   * sched_wait_until -> sched_lock), so a panic fired from inside ANY
   * lock holder — its own reporter included — would deadlock silently
   * before printing a single character. A garbled line beats a wedge. */
  char buf[256];
  va_start(ap, fmt);
  moosk_vsnprintf(buf, sizeof(buf), fmt, ap);
  va_end(ap);

  earlycon_puts("PANIC: ");
  earlycon_puts(buf);
  earlycon_puts("\n");

  hal::hal_irq_disable();
  for (;;)
    hal::hal_idle();
}

static int cmd_debug(struct console *con, int argc, const char *const *argv) {
  if (argc > 1 && !strcmp(argv[1], "on"))
    moosk_debug = true;
  else if (argc > 1 && !strcmp(argv[1], "off"))
    moosk_debug = false;
  sh_printf(con, "debug: %s\n", moosk_debug ? "on" : "off");
  return 0;
}
SHELL_CMD("debug", "show or set debug logs (debug [on|off])", cmd_debug);
} /* namespace moos */
