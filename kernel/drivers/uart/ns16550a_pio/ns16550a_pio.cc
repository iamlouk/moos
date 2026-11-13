/* NS16550A UART, port-I/O flavor (x86 pc: 0x3f8, reg stride 1, same
 * register layout as the mmio flavor — access differs only). All
 * register logic lives in ns16550a_core.hh; this frontend only supplies
 * the port byte accessors and the ops vtable. One instance (the boot
 * console). */
#include <stdint.h>

#include "console.hh"
#include "sched.hh"

#if defined(__x86_64__)

#include "hal.hh"
#include "../ns16550a/ns16550a_core.hh"
#include "ns16550a_pio.hh"
namespace moos {
namespace hal {
namespace ns16550a_pio {

static uint8_t rd8(uintptr_t a) { return hal_in8((uint16_t)a); }
static void wr8(uintptr_t a, uint8_t v) { hal_out8((uint16_t)a, v); }
static const struct ns16550a_core::io io = {rd8, wr8};
static struct ns16550a_core::uart uart(&io);

const struct uart_ops ns16550a_pio_uart_ops = {
    .name = "ns16550a-pio",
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

} /* namespace ns16550a_pio */
} /* namespace hal */
} /* namespace moos */
#endif /* __x86_64__ */
