#include <stdarg.h>
#include <stdint.h>

#include "console.hh"
#include "hal.hh"
#include "moosk/printf.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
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
  /* no tx lock from trap/isr context (cannot sleep there); a rare
   * garbled kernel line beats a deadlocked panic path */
  bool lock = sched_started() && !sched_in_trap();
  if (lock)
    con_tx_lock(con);
  moosk_vprintf(con_emit, NULL, fmt, ap);
  if (lock)
    con_tx_unlock(con);
  va_end(ap);
}

void panic(const char *fmt, ...) {
  va_list ap;

  /* emit DIRECTLY, never through printk: panics fire from arbitrary
   * contexts, often inside locks (sched_lock & co) whose waitq paths
   * would self-deadlock before printing a single character — a garbled
   * panic line beats a silent wedge */
  for (const char *s = "PANIC: "; *s; s++)
    con_emit(NULL, *s);
  va_start(ap, fmt);
  vprintf_out(con_emit, NULL, fmt, ap);
  va_end(ap);
  con_emit(NULL, '\n');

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
