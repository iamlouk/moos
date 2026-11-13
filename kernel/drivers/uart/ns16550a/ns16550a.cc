/* NS16550A UART, memory-mapped flavor (rv64 qemu virt 0x10000000).
 * All register logic lives in ns16550a_core.hh; this frontend only
 * supplies the mmio byte accessors and the ops vtable. */
#include <stdint.h>

#include "hal.hh"
#include "ns16550a.hh"
#include "ns16550a_core.hh"
namespace moos {
namespace hal {
namespace ns16550a {

static uint8_t rd8(uintptr_t a) { return hal_read8(a); }
static void wr8(uintptr_t a, uint8_t v) { hal_write8(a, v); }
static const struct ns16550a_core::io io = {rd8, wr8};
static struct ns16550a_core::uart uart(&io);

const struct uart_ops ns16550a_uart_ops = {
    .name = "ns16550a",
    .init = [](uintptr_t base, uint32_t clock) { uart.init(base, clock); },
    .putc = [](uintptr_t base, char c) { uart.putc(base, c); },
    .puts = [](uintptr_t base, moosk::strref s) { uart.puts(base, s); },
    .irq_enable = [](uintptr_t base) { uart.irq_enable(base); },
    .rx_isr = []() { uart.rx_isr(); },
    .getc_nb = []() { return uart.getc_nb(); },
    .rx_pending = []() { return uart.rx_pending(); },
    .rx_push = [](char c) { uart.rx_push(c); },
    .rx_drops = []() { return uart.rx_drops(); },
};
} /* namespace ns16550a */
} /* namespace hal */
} /* namespace moos */
