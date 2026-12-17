#include <stdarg.h>
#include <stdint.h>

#include "config.hh"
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

/* Deferred IRQ-context output: an ISR cannot take the tx sleep lock, so
 * printk from IRQ context buffers the formatted line here; the next
 * task-context printk drains it under the tx lock so lines don't
 * interleave byte-by-byte across harts. */
#define DEFER_N cfg::printk_defer_n
#define DEFER_LEN cfg::printk_defer_len
static moosk::spinlock defer_lock;
static char defer_ring[DEFER_N][DEFER_LEN] MOOSK_GUARDED_BY(defer_lock);
static unsigned defer_head MOOSK_GUARDED_BY(defer_lock);
static unsigned defer_tail MOOSK_GUARDED_BY(defer_lock);

static void defer_push(const char *fmt, va_list ap) {
  /* save/restore, NOT disable/enable: in IRQ context SIE is already 0 and
   * an unconditional enable would leave interrupts ON for the rest of the
   * ISR — a sched_wake_all later in the same ISR (uart/vserial rx path)
   * would then trip the "sched_lock with irqs enabled" panic */
  unsigned long ie = hal::hal_irq_save();
  {
    moosk::guard<moosk::spinlock> g(&defer_lock);
    unsigned next = (defer_head + 1) % DEFER_N;
    if (next != defer_tail) { /* full: drop */
      moosk_vsnprintf(defer_ring[defer_head], DEFER_LEN, fmt, ap);
      defer_head = next;
    }
  }
  hal::hal_irq_restore(ie);
}

/* emit pending IRQ-context lines; called with tx lock held, task ctx */
static void defer_drain(struct console *con) {
  char buf[DEFER_LEN];
  for (;;) {
    unsigned long ie = hal::hal_irq_save();
    bool empty = false;
    unsigned len = 0;
    {
      moosk::guard<moosk::spinlock> g(&defer_lock);
      if (defer_head == defer_tail) {
        empty = true;
      } else {
        const char *src = defer_ring[defer_tail];
        for (; len < DEFER_LEN && src[len]; len++)
          buf[len] = src[len];
        defer_tail = (defer_tail + 1) % DEFER_N;
      }
    }
    hal::hal_irq_restore(ie);
    if (empty)
      return;
    con_puts(con, moosk::strref(buf, len));
  }
}

/* channel-agnostic format entry (shell, other consoles) */
void vprintf_out(printk_emit_fn out, void *oarg, const char *fmt, va_list ap) {
  moosk_vprintf(out, oarg, fmt, ap);
}

/* The tx lock is taken only where the caller may take it: whatever
 * -Wthread-safety cannot express here (the context test below) leaves this
 * entry out of the analysis. */
void printk(const char *fmt, ...) MOOSK_NO_TSA;
void printk(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  struct console *con = console_boot();
  /* Take the tx lock in every context that may WAIT for it: task context
   * (including inside a syscall trap), the pre-scheduler boot context
   * (single-threaded, takes the flag directly) and a hart before its first
   * pick (its holder is always a task on another cpu). An ISR and the
   * per-cpu idle task may not, so they hand the line to the deferred ring:
   * they would spin on the console lock with irqs off, and the holder — a
   * task the scheduler descheduled mid-region — could never run again (that
   * livelock burnt a hart under 4-way console flood). */
  bool may_wait = !trap_in_irq() && !sched_current_is_idle();
  if (may_wait) {
    moosk::guard<sleep_lock> g(&con->tx);
    defer_drain(con); /* flush IRQ-context lines before our own */
    moosk_vprintf(con_emit, NULL, fmt, ap);
  } else {
    /* cannot sleep here: defer to the next task-context printk so the line
     * doesn't interleave with a locked emitter on another hart */
    defer_push(fmt, ap);
  }
  va_end(ap);
}

void panic(const char *fmt, ...) {
  va_list ap;

  /* emit through the ARCH EARLY CONSOLE ONLY (SBI putchar / raw uart):
   * the regular console path takes locks and sleeps (con_tx_lock ->
   * sched_wait_until -> sched_lock), so a panic fired from inside ANY
   * lock holder — its own reporter included — would deadlock silently
   * before printing a single character. A garbled line beats a wedge.
   *
   * ONE earlycon_puts for the whole line: the earlycon bypasses the
   * console tx region, so emitting "PANIC: ", the message and "\n" as
   * three calls let another hart's console line land in the middle of
   * the panic report. */
  constexpr moosk::strref prefix = "PANIC: ";
  char buf[256];
  unsigned n = 0;
  for (unsigned i = 0; i < prefix.size(); i++)
    buf[n++] = prefix[i];
  va_start(ap, fmt);
  int m = moosk_vsnprintf(buf + n, sizeof(buf) - n, fmt, ap);
  va_end(ap);
  if (m < 0)
    m = 0;
  if ((size_t)m >= sizeof(buf) - n)
    m = (int)(sizeof(buf) - n) - 1;
  n += (unsigned)m;
  buf[n++] = '\n';
  earlycon_puts(moosk::strref(buf, n));

  hal::hal_irq_disable();
  for (;;)
    hal::hal_idle();
}

SHELL_CMD("debug", "show or set debug logs (debug [on|off])",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (argc > 1 && argv[1] == "on")
              moosk_debug = true;
            else if (argc > 1 && argv[1] == "off")
              moosk_debug = false;
            sh_printf(con, "debug: %s\n", moosk_debug ? "on" : "off");
            return 0;
          });
} /* namespace moos */
