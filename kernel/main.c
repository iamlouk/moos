/* moosk kernel entry */
#include "drivers/uart/ns16550a/ns16550a.h"
#include "arch/rv64/hal.h"

/* QEMU riscv64 virt: ns16550a at 0x10000000, 24MHz virtual clock */
#define UART0_BASE    0x10000000UL
#define UART0_CLOCK   24000000UL
#define UART0_BAUD    115200UL

void kmain(void)
{
    ns16550a_init(UART0_BASE, UART0_CLOCK, UART0_BAUD);
    ns16550a_puts(UART0_BASE, "moosk: hello world\n");

    /* done: idle, don't busy wait */
    for (;;)
        hal_idle();
}
