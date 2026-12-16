/* NS16550A shared core: register layout, init, rx ring + tx waitq.
 * The mmio and port-io frontends differ ONLY in the byte accessors, so
 * they both instantiate this with their own `struct io`. One instance
 * per build (the boot console). */
#ifndef NS16550A_CORE_HH
#define NS16550A_CORE_HH

#include <stdint.h>

#include "config.hh"
#include "console.hh"
#include "drivers/rxring.hh"
#include "hal.hh"
#include "sched.hh"
namespace moos {
namespace hal {
namespace ns16550a_core {

enum {
  RBR = 0,
  THR = 0,
  DLL = 0,
  IER = 1,
  DLM = 1,
  IIR = 2,
  FCR = 2,
  LCR = 3,
  LSR = 5,
};
enum {
  LCR_8N1 = 0x03,
  LCR_DLAB = 0x80,
  IER_RDA = 0x01,
  IER_ETBEI = 0x02,
  LSR_THRE = 0x20,
  LSR_DR = 0x01,
};
enum { UART_BAUD = 115200 };
enum { RXRING = cfg::con_uart_rx_ring };

/* byte accessors: mmio hal_read8/hal_write8 vs x86 hal_in8/hal_out8 */
struct io {
  uint8_t (*read8)(uintptr_t addr);
  void (*write8)(uintptr_t addr, uint8_t v);
};

struct uart {
  const struct io *io;
  uintptr_t rx_base;
  volatile char rxbuf[RXRING];
  struct rxring rx;
  struct waitq tx_wq;

  /* NOTE: must stay a constant initializer (no ctor body) — the kernel
   * does not run .init_array, `uart(&io)` is statically initialized */
  uart(const struct io *io_) : io(io_) {}

  void init(uintptr_t base, uint32_t clock_hz) {
    rx.init(rxbuf, RXRING);
    uint32_t div = (clock_hz + 8 * UART_BAUD) / (16 * UART_BAUD);
    io->write8(base + IER, 0x00);
    io->write8(base + LCR, LCR_DLAB);
    io->write8(base + DLL, div & 0xff);
    io->write8(base + DLM, (div >> 8) & 0xff);
    io->write8(base + LCR, LCR_8N1);
    /* no FCR write: it resets the fifo and drops bytes that arrived
       between qemu start and kmain */
  }

  /* pred for the tx wait: THRE, arming the tx-empty irq before sleeping */
  bool tx_thre(uintptr_t base) {
    if (io->read8(base + LSR) & LSR_THRE)
      return true;
    io->write8(base + IER, IER_RDA | IER_ETBEI);
    return false;
  }
  static bool tx_thre_pred(void *ctx) {
    struct tx_ctx *tc = (struct tx_ctx *)ctx;
    return tc->u->tx_thre(tc->base);
  }
  struct tx_ctx {
    struct uart *u;
    uintptr_t base;
  };

  void putc(uintptr_t base, char c) {
    /* sched_may_block, NOT sched_started: a secondary hart in bring-up
     * (or the idle task) has no current task and must never block on a
     * waitq — sched_wait_until would deref a NULL current */
    if (sched_may_block()) { /* any task ctx (incl. trap handlers) may sleep */
      struct tx_ctx tc = {this, base};
      hal::hal_irq_disable();
      sched_wait_until(&tx_wq, tx_thre_pred, &tc);
      io->write8(base + THR, (uint8_t)c); /* write inside the lock: an irq
                                             printk between check and write
                                             would overflow the fifo */
      hal::hal_irq_enable();
      return;
    }
    while (!(io->read8(base + LSR) & LSR_THRE))
      ; /* boot/irq context: bounded poll */
    io->write8(base + THR, (uint8_t)c);
  }

  void puts(uintptr_t base, moosk::strref s) {
    for (unsigned i = 0; i < s.size(); i++)
      putc(base, s[i]);
  }

  void irq_enable(uintptr_t base) {
    rx_base = base;
    io->write8(base + IER, IER_RDA);
  }

  void rx_isr(void) {
    while (io->read8(rx_base + LSR) & LSR_DR)
      rx.push((char)io->read8(rx_base + RBR));
    if (io->read8(rx_base + LSR) & LSR_THRE) {
      io->write8(rx_base + IER, IER_RDA); /* tx drained: off + wake */
      sched_wake_all(&tx_wq);
    }
  }

  int getc_nb(void) { return rx.pop(); }

  bool rx_pending(void) { return rx.pending(); }
  void rx_push(char c) { rx.push(c); }

  unsigned rx_drops() { return rx.drops; }
};

} /* namespace ns16550a_core */
} /* namespace hal */
} /* namespace moos */
#endif /* NS16550A_CORE_HH */
