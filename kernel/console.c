#include "console.h"

static const struct uart_ops *ops;
static uintptr_t base;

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

void console_irq_enable(void) {
  if (ops)
    ops->irq_enable(base);
}

void console_rx_isr(void) {
  if (ops)
    ops->rx_isr();
}
