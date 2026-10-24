/* NS16550A UART: byte-stride regs, polling TX, rx irq into a ring. */
#include <stdint.h>

#include "arch/rv64/hal.h"
#include "ns16550a.h"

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

#define LCR_8N1 0x03
#define LCR_DLAB 0x80
#define IER_RDA 0x01
#define LSR_THRE 0x20
#define LSR_DR 0x01

#define UART_BAUD 115200
#define RXRING 256

/* rx ring for the console instance */
static uintptr_t rx_base;
static volatile char rxbuf[RXRING];
static volatile unsigned rx_head, rx_tail;

static void init(uintptr_t base, uint32_t clock_hz) {
  uint32_t div = (clock_hz + 8 * UART_BAUD) / (16 * UART_BAUD);

  hal_write8(base + IER, 0x00);
  hal_write8(base + LCR, LCR_DLAB);
  hal_write8(base + DLL, div & 0xff);
  hal_write8(base + DLM, (div >> 8) & 0xff);
  hal_write8(base + LCR, LCR_8N1);
  /* no FCR write: it resets the fifo and drops bytes that arrived
     between qemu start and kmain */
}

static void uart_putc(uintptr_t base, char c) {
  while (!(hal_read8(base + LSR) & LSR_THRE))
    ;
  hal_write8(base + THR, (uint8_t)c);
}

static void uart_puts(uintptr_t base, const char *s) {
  while (*s)
    uart_putc(base, *s++);
}

static void irq_enable(uintptr_t base) {
  rx_base = base;
  hal_write8(base + IER, IER_RDA);
}

static void rx_isr(void) {
  while (hal_read8(rx_base + LSR) & LSR_DR) {
    char c = (char)hal_read8(rx_base + RBR);
    unsigned next = (rx_head + 1) % RXRING;
    if (next != rx_tail) { /* drop on overflow */
      rxbuf[rx_head] = c;
      rx_head = next;
    }
  }
}

static int getc_nb(void) {
  if (rx_tail == rx_head)
    return -1;
  char c = rxbuf[rx_tail];
  rx_tail = (rx_tail + 1) % RXRING;
  return (unsigned char)c;
}

const struct uart_ops ns16550a_uart_ops = {
    .name = "ns16550a",
    .init = init,
    .putc = uart_putc,
    .puts = uart_puts,
    .irq_enable = irq_enable,
    .rx_isr = rx_isr,
    .getc_nb = getc_nb,
};
