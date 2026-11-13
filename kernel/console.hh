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
  /* optional: inject one input byte (e.g. virtio-keyboard events) into the
   * rx ring; NULL = channel cannot be fed (input dropped) */
  void (*rx_push)(char c);
};

/* console channel: driver vtable + instance state */
struct console {
  const struct uart_ops *ops;
  uintptr_t base;
  struct waitq rx_wq;  /* blocked con_getc() readers */
  struct sleep_lock tx; /* tx region: sleeping lock, see sched.hh */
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

/* per-channel API. putc/puts MAY block in task ctx (the virtio-serial
 * channel sleeps per char on its tx queue inside the tx region); the
 * nb/pending variants never block. */
void con_putc(struct console *c, char ch) MOOSK_MAY_BLOCK;
void con_puts(struct console *c, const char *s) MOOSK_MAY_BLOCK;
int con_getc(struct console *c) MOOSK_MAY_BLOCK;    /* blocking (task ctx) */
int con_getc_nb(struct console *c) MOOSK_NO_BLOCK;  /* ring pop, -1 if empty */
bool con_rx_pending(struct console *c) MOOSK_NO_BLOCK; /* readable?, no pop */

/* tx atomicity for a multi-char print region (a whole line): printers
 * SLEEP inside the region (vserial waits per char for tx completion),
 * so irq-off cannot make it atomic — this is a sleep_lock (sched.hh).
 * printk skips it in IRQ context only (an ISR cannot sleep); a syscall
 * trap CAN sleep and takes it, otherwise a user task's debug line
 * interleaves with the shell's output on another hart. */
void con_tx_lock(struct console *c) MOOSK_NONNULL(1) MOOSK_ACQUIRE(c->tx)
    MOOSK_MAY_BLOCK;
void con_tx_unlock(struct console *c) MOOSK_NONNULL(1) MOOSK_RELEASE(c->tx)
    MOOSK_NO_BLOCK;
/* irq entry for channel c's device: drain + wake readers (never blocks) */
void console_rx_isr_con(struct console *c) MOOSK_NO_BLOCK;
/* inject one input byte into channel c (rx_push op) + wake readers */
void con_rx_push(struct console *c, char ch) MOOSK_NO_BLOCK;

/* channel-0 shorthands (printk & friends) */
void console_putc(char c) MOOSK_MAY_BLOCK;
void console_puts(const char *s) MOOSK_MAY_BLOCK;
int console_getc(void) MOOSK_MAY_BLOCK;
int console_getc_nb(void) MOOSK_NO_BLOCK;
void console_irq_enable(void);
void console_rx_isr(void);

} /* namespace moos */

#endif /* CONSOLE_H */
