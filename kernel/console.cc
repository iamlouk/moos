/* Console channels: boot uart (0) + extra registered channels. */
#include <stddef.h>

#include "console.hh"
#include "hal.hh"
#include "printk.hh"
namespace moos {

#define NCONSOLES 2

static struct console consoles[NCONSOLES];
static unsigned nconsoles;

int console_init(const struct uart_ops *ops, uintptr_t base,
                 uint32_t clock_hz) {
  if (!ops)
    return -1;
  struct console *c = console_register(ops, base);
  if (!c)
    return -1;
  ops->init(base, clock_hz);
  return 0;
}

struct console *console_register(const struct uart_ops *ops, uintptr_t base) {
  if (nconsoles >= NCONSOLES || !ops)
    return NULL;
  struct console *c = &consoles[nconsoles++];
  c->ops = ops;
  c->base = base;
  c->rx_wq.head = NULL;
  c->tx_wq.head = NULL;
  c->tx_busy = false;
  c->tx_owner = NULL;
  return c;
}

struct console *console_boot(void) { return &consoles[0]; }

const char *console_name(void) {
  return consoles[0].ops ? consoles[0].ops->name : "none";
}

void con_putc(struct console *c, char ch) {
  if (c->ops)
    c->ops->putc(c->base, ch);
}

void con_puts(struct console *c, const char *s) {
  if (c->ops)
    c->ops->puts(c->base, s);
}

/* tx region lock: printers sleep inside (vserial per-char completion),
 * so this is a sleeping lock, not irq-off. The tx path re-enables
 * irqs itself while waiting (con_getc shape). The CLAIM must be an
 * atomic test-and-set: multiple harts print concurrently (SMP) and a
 * plain flag read/write lets two printers interleave on the uart. */
/* pred for con_tx_lock: try to take the console tx claim (side effect!)
 * — runs under sched_lock, so the claim and the sleep are one critical
 * section and the holder's clear+wake cannot slip between. */
static bool tx_acquire(void *ctx) {
  struct console *c = (struct console *)ctx;
  return !__atomic_test_and_set(&c->tx_busy, __ATOMIC_ACQUIRE);
}

void con_tx_lock(struct console *c) {
  /* TRIPWIRE (permanent): re-acquiring the tx region from the task that
   * already holds it is a self-deadlock (the waitq can never be woken).
   * The usual cause is a printk from a fault handler that fired inside
   * a print region. Panic loudly instead of wedging. */
  if (c->tx_owner && c->tx_owner == sched_current())
    panic("console: recursive tx lock (task %s)\n", c->tx_owner->name);
  if (!sched_started()) { /* boot ctx: single sequential printer.
                           * tx_owner stays NULL: this_cpu() is not
                           * valid yet (tpidr_el1 is set in start.S
                           * before the first printk, but the per-cpu
                           * current task does not exist). */
    c->tx_busy = true;
    return;
  }
  /* The idle task (and the pre-scheduler boot context) must never block
   * on a waitq: a woken idle lands on the SHARED ready list and may run
   * on another cpu — two harts in one task. tx_busy is only held for
   * the short non-blocking emit, so spinning is bounded. */
  if (!sched_may_block()) {
    while (__atomic_test_and_set(&c->tx_busy, __ATOMIC_ACQUIRE))
      ;
    c->tx_owner = sched_current();
    return;
  }
  hal::hal_irq_disable();
  sched_wait_until(&c->tx_wq, tx_acquire, c);
  hal::hal_irq_enable();
  c->tx_owner = sched_current();
}

void con_tx_unlock(struct console *c) {
  c->tx_owner = NULL;
  if (!sched_started()) {
    c->tx_busy = false;
    return;
  }
  hal::hal_irq_disable();
  __atomic_clear(&c->tx_busy, __ATOMIC_RELEASE);
  sched_wake_all(&c->tx_wq);
  hal::hal_irq_enable();
}

int con_getc_nb(struct console *c) { return c->ops ? c->ops->getc_nb() : -1; }

bool con_rx_pending(struct console *c) {
  return c->ops && c->ops->rx_pending ? c->ops->rx_pending() : false;
}

/* pred for con_getc: a byte is buffered on this channel */
static bool rx_ready(void *ctx) {
  struct console *c = (struct console *)ctx;
  return con_rx_pending(c);
}

/* blocking read: sleeps the task until the channel has a byte */
int con_getc(struct console *c) {
  if (!c->ops)
    return -1;
  if (!sched_started())
    return con_getc_nb(c); /* boot context: poll */
  hal::hal_irq_disable();
  for (;;) {
    sched_wait_until(&c->rx_wq, rx_ready, c);
    int ch = con_getc_nb(c);
    if (ch >= 0) {
      hal::hal_irq_enable();
      return ch;
    }
  }
}

void console_rx_isr_con(struct console *c) {
  if (c->ops && c->ops->rx_isr)
    c->ops->rx_isr();
  sched_wake_all(&c->rx_wq);
}

/* ---- channel-0 shorthands (printk & friends) ---- */
void console_putc(char c) { con_putc(console_boot(), c); }
void console_puts(const char *s) { con_puts(console_boot(), s); }
int console_getc(void) { return con_getc(console_boot()); }
int console_getc_nb(void) { return con_getc_nb(console_boot()); }

void console_irq_enable(void) {
  struct console *c = console_boot();
  if (c->ops)
    c->ops->irq_enable(c->base);
}

void console_rx_isr(void) { console_rx_isr_con(console_boot()); }
} /* namespace moos */
