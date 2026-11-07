/* Console abstraction: channels (boot uart, virtio-serial ports, ...)
 * behind a uart_ops vtable. Kernel core sees consoles, not drivers. */
#ifndef CONSOLE_H
#define CONSOLE_H

#include <stdint.h>

#include "moosk/attrs.hh"

#include "sched.hh"

namespace moos {

/* Driver vtable, one instance per console channel. */
struct uart_ops {
  const char *name;
  void (*init)(uintptr_t base, uint32_t clock_hz);
  void (*putc)(uintptr_t base, char c);
  void (*puts)(uintptr_t base, const char *s);
  void (*irq_enable)(uintptr_t base); /* enable rx irq -> ring */
  void (*rx_isr)(void);
  int (*getc_nb)(void);     /* ring pop, -1 if empty */
  bool (*rx_pending)(void); /* ring non-empty, does NOT pop */
};

/* console channel: driver vtable + instance state */
struct console {
  const struct uart_ops *ops;
  uintptr_t base;
  struct waitq rx_wq; /* blocked con_getc() readers */
  bool tx_busy;       /* tx region held (sleeping lock, see below) */
  struct waitq tx_wq; /* tasks waiting for the tx region */
  struct task *tx_owner; /* holder, for the recursive-acquire tripwire */
  unsigned tx_depth;     /* nested lock count, for the tripwires */
  /* depth of "emitting WITHOUT the tx region" (printk from IRQ context
   * only: an ISR cannot sleep). con_putc accepts a byte outside a tx
   * region only while this is non-zero, so the tripwire tests the
   * CALLER'S DECISION instead of re-deriving it from trap state that a
   * task switch can change mid-emit. */
  unsigned nolock_depth;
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
int con_getc(struct console *c);        /* blocking (task ctx) */
int con_getc_nb(struct console *c);     /* ring pop, -1 if empty */
bool con_rx_pending(struct console *c); /* readable?, does NOT pop */

/* tx atomicity for a multi-char print region (a whole line): printers
 * SLEEP inside the region (vserial waits per char for tx completion),
 * so irq-off cannot make it atomic — this is a sleeping lock instead
 * (busy flag + wait queue, mm_lock style). printk skips it in IRQ
 * context only (an ISR cannot sleep); a syscall trap CAN sleep and
 * takes it, otherwise a user task's debug line interleaves with the
 * shell's output on another hart. */
void con_tx_lock(struct console *c) MOOSK_NONNULL(1);
void con_tx_unlock(struct console *c) MOOSK_NONNULL(1);
/* irq entry for channel c's device: drain + wake readers */
void console_rx_isr_con(struct console *c);

/* channel-0 shorthands (printk & friends) */
void console_putc(char c);
void console_puts(const char *s);
int console_getc(void);
int console_getc_nb(void);
void console_irq_enable(void);
void console_rx_isr(void);

} /* namespace moos */

#endif /* CONSOLE_H */
