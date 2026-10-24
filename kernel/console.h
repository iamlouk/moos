/* Console abstraction: channels (boot uart, virtio-serial ports, ...)
 * behind a uart_ops vtable. Kernel core sees consoles, not drivers. */
#ifndef CONSOLE_H
#define CONSOLE_H

#include <stdint.h>

#include "sched.h"

/* Driver vtable, one instance per console channel. */
struct uart_ops {
  const char *name;
  void (*init)(uintptr_t base, uint32_t clock_hz);
  void (*putc)(uintptr_t base, char c);
  void (*puts)(uintptr_t base, const char *s);
  void (*irq_enable)(uintptr_t base); /* enable rx irq -> ring */
  void (*rx_isr)(void);
  int (*getc_nb)(void); /* ring pop, -1 if empty */
};

/* console channel: driver vtable + instance state */
struct console {
  const struct uart_ops *ops;
  uintptr_t base;
  struct waitq rx_wq; /* blocked con_getc() readers */
};

/* boot console (channel 0); printk target */
int console_init(const struct uart_ops *ops, uintptr_t base, uint32_t clock_hz);
/* extra channels (virtio-serial port, ...); NULL when full */
struct console *console_register(const struct uart_ops *ops, uintptr_t base);
struct console *console_boot(void);
const char *console_name(void);

/* per-channel API */
void con_putc(struct console *c, char ch);
void con_puts(struct console *c, const char *s);
int con_getc(struct console *c);    /* blocking (task ctx) */
int con_getc_nb(struct console *c); /* ring pop, -1 if empty */
/* irq entry for channel c's device: drain + wake readers */
void console_rx_isr_con(struct console *c);

/* channel-0 shorthands (printk & friends) */
void console_putc(char c);
void console_puts(const char *s);
int console_getc(void);
int console_getc_nb(void);
void console_irq_enable(void);
void console_rx_isr(void);

#endif /* CONSOLE_H */
