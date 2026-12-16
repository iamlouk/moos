/* PL011 UART: rx irq into a ring, tx sleeps in task context (TX irq)
 * and polls in boot/irq context. */
#include <stdint.h>

#include "config.hh"
#include "drivers/rxring.hh"
#include "hal.hh"
#include "pl011.hh"
#include "sched.hh"
namespace moos {
namespace hal {
namespace pl011 {

enum {
  DR = 0x00,
  FR = 0x18,
  IBRD = 0x24,
  FBRD = 0x28,
  LCRH = 0x2c,
  CR = 0x30,
  IMSC = 0x38,
  ICR = 0x44,
};

#define FR_TXFF 0x20
#define FR_RXFE 0x10
#define LCRH_8N1_FIFO 0x70
#define CR_UARTEN_RX_TX 0x301
#define IMSC_RXIM 0x10
#define IMSC_TXIM 0x20
#define UART_BAUD 115200

#define RXRING cfg::con_uart_rx_ring

static uintptr_t rx_base;
static volatile char rxbuf[RXRING];
static struct rxring rx;
static bool rx_masked;
static struct waitq tx_wq;

static void init(uintptr_t base, uint32_t clock_hz) {
  uint32_t div = (clock_hz + 8 * UART_BAUD) / (16 * UART_BAUD);

  hal_write32(base + CR, 0x00);
  hal_write32(base + ICR, 0x7ff); /* clear pending */
  hal_write32(base + IBRD, div & 0xffff);
  hal_write32(base + FBRD, 0);
  hal_write32(base + LCRH, LCRH_8N1_FIFO);
  hal_write32(base + CR, CR_UARTEN_RX_TX);
}

/* pred for the tx wait: fifo drained, arming the tx irq before sleeping */
static bool tx_not_full(void *ctx) {
  uintptr_t base = (uintptr_t)ctx;
  if (!(hal_read32(base + FR) & FR_TXFF))
    return true;
  hal_write32(base + IMSC, hal_read32(base + IMSC) | IMSC_TXIM);
  return false;
}

static void uart_putc(uintptr_t base, char c) {
  /* sched_may_block, NOT sched_started: a secondary hart in bring-up
   * (or the idle task) has no current task and must never block.
   * Trap state is deliberately NOT consulted: a syscall trap CAN sleep
   * (console.hh), so excluding traps made every user-task write()
   * busy-poll the fifo with irqs enabled instead of sleeping on the tx
   * waitq the way rv64 does. Only irq context must poll, and that is
   * what sched_may_block already excludes. */
  if (sched_may_block()) {
    hal_irq_disable();
    sched_wait_until(&tx_wq, tx_not_full, (void *)base);
    hal_write32(base + DR, (uint8_t)c); /* write inside the lock: an irq
                                           printk between check and write
                                           would overflow the fifo */
    hal_irq_enable();
    return;
  }
  while (hal_read32(base + FR) & FR_TXFF)
    ; /* boot/irq context: bounded poll */
  hal_write32(base + DR, (uint8_t)c);
}

static void uart_puts(uintptr_t base, moosk::strref s) {
  for (unsigned i = 0; i < s.size(); i++)
    uart_putc(base, s[i]);
}

static void irq_enable(uintptr_t base) {
  rx_base = base;
  rx.init(rxbuf, RXRING);
  hal_write32(base + IMSC, hal_read32(base + IMSC) | IMSC_RXIM);
}

/* A full ring masks the rx source: the irq is level-triggered, so leaving it
 * armed would re-enter this isr forever while the ring has no room. */
static void rx_mask(bool mask) {
  if (rx_masked == mask)
    return;
  rx_masked = mask;
  uint32_t v = hal_read32(rx_base + IMSC);
  hal_write32(rx_base + IMSC, mask ? (v & ~IMSC_RXIM) : (v | IMSC_RXIM));
}

static void rx_isr(void) {
  for (;;) {
    if (hal_read32(rx_base + FR) & FR_RXFE)
      break;
    if (rx.full()) {
      rx_mask(true); /* resumed by getc_nb once the reader made room */
      break;
    }
    rx.push((char)hal_read32(rx_base + DR));
  }
  if (!(hal_read32(rx_base + FR) & FR_TXFF)) {
    hal_write32(rx_base + IMSC,
                hal_read32(rx_base + IMSC) & ~IMSC_TXIM); /* + wake */
    sched_wake_all(&tx_wq);
  }
}

static int getc_nb(void) {
  int c = rx.pop();
  /* Unmask at empty, not at the first free slot: unmasking with a full-ish
   * ring turns one input burst into one interrupt per byte. */
  if (!rx.pending())
    rx_mask(false);
  return c;
}

static bool rx_pending(void) { return rx.pending(); }

static void rx_push(char c) { rx.push(c); }

static unsigned rx_drops(void) { return rx.drops; }

const struct uart_ops pl011_uart_ops = {
    .name = "pl011",
    .init = init,
    .putc = uart_putc,
    .puts = uart_puts,
    .irq_enable = irq_enable,
    .rx_isr = rx_isr,
    .getc_nb = getc_nb,
    .rx_pending = rx_pending,
    .rx_push = rx_push,
    .rx_drops = rx_drops,
};
} /* namespace pl011 */
} /* namespace hal */
} /* namespace moos */
