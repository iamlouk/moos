/* Console channels: boot uart (0) + extra registered channels. */
#include <stddef.h>

#include "console.hh"
#include "hal.hh"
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
 * irqs itself while waiting (con_getc shape). */
void con_tx_lock(struct console *c) {
  if (!sched_started()) { /* boot ctx: single sequential printer */
    c->tx_busy = true;
    return;
  }
  hal::hal_irq_disable();
  while (c->tx_busy)
    sched_wait(&c->tx_wq);
  c->tx_busy = true;
  hal::hal_irq_enable();
}

void con_tx_unlock(struct console *c) {
  if (!sched_started()) {
    c->tx_busy = false;
    return;
  }
  hal::hal_irq_disable();
  c->tx_busy = false;
  sched_wake_all(&c->tx_wq);
  hal::hal_irq_enable();
}

int con_getc_nb(struct console *c) { return c->ops ? c->ops->getc_nb() : -1; }

bool con_rx_pending(struct console *c) {
  return c->ops && c->ops->rx_pending ? c->ops->rx_pending() : false;
}

/* blocking read: sleeps the task until the channel has a byte */
int con_getc(struct console *c) {
  if (!c->ops)
    return -1;
  if (!sched_started())
    return con_getc_nb(c); /* boot context: poll */
  hal::hal_irq_disable();
  for (;;) {
    int ch = con_getc_nb(c);
    if (ch >= 0) {
      hal::hal_irq_enable();
      return ch;
    }
    sched_wait(&c->rx_wq);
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
