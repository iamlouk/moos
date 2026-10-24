#include "console.h"
#include "hal.h"
#include "sched.h"

static const struct uart_ops *ops;
static uintptr_t base;
static struct waitq rx_wq; /* zero head = empty */

int console_init(const struct uart_ops *o, uintptr_t b, uint32_t clock_hz) {
  if (!o)
    return -1;
  ops = o;
  base = b;
  ops->init(base, clock_hz);
  return 0;
}

const char *console_name(void) { return ops ? ops->name : "none"; }

void console_putc(char c) {
  if (ops)
    ops->putc(base, c);
}

void console_puts(const char *s) {
  if (ops)
    ops->puts(base, s);
}

int console_getc_nb(void) { return ops ? ops->getc_nb() : -1; }

/* blocking read: sleeps the task until the rx ring has a byte */
int console_getc(void) {
  if (!ops)
    return -1;
  if (!sched_started() || sched_in_trap())
    return console_getc_nb(); /* boot/irq context: poll */
  hal_irq_disable();
  for (;;) {
    int c = ops->getc_nb();
    if (c >= 0) {
      hal_irq_enable();
      return c;
    }
    sched_wait(&rx_wq);
  }
}

void console_irq_enable(void) {
  if (ops)
    ops->irq_enable(base);
}

void console_rx_isr(void) {
  if (ops)
    ops->rx_isr();
  sched_wake_all(&rx_wq); /* wake blocked console_getc tasks */
}
