/* Console abstraction: kernel core sees this, not the uart driver. */
#ifndef CONSOLE_H
#define CONSOLE_H

#include <stdint.h>

/* Driver vtable, register the matching one via console_init(). */
struct uart_ops {
  const char *name;
  void (*init)(uintptr_t base, uint32_t clock_hz);
  void (*putc)(uintptr_t base, char c);
  void (*puts)(uintptr_t base, const char *s);
  void (*irq_enable)(uintptr_t base); /* enable rx irq -> ring */
  void (*rx_isr)(void);
  int (*getc_nb)(void); /* ring pop, -1 if empty */
};

int console_init(const struct uart_ops *ops, uintptr_t base, uint32_t clock_hz);
const char *console_name(void);
void console_putc(char c);
void console_puts(const char *s);
int console_getc(void);    /* blocking (task ctx) */
int console_getc_nb(void); /* ring pop, -1 if empty */
void console_irq_enable(void);
void console_rx_isr(void);

#endif /* CONSOLE_H */
