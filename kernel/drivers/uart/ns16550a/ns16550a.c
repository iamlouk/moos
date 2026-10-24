/* NS16550A UART, byte-stride registers, polling only. */
#include "drivers/uart/ns16550a/ns16550a.h"
#include "arch/rv64/hal.h"

/* register offsets */
enum {
    RBR = 0, THR = 0, DLL = 0,
    IER = 1, DLM = 1,
    IIR = 2, FCR = 2,
    LCR = 3,
    MCR = 4,
    LSR = 5,
};

#define LCR_8N1      0x03
#define LCR_DLAB     0x80
#define LSR_THRE     0x20    /* transmit holding register empty */
#define LSR_DR       0x01    /* data ready */

void ns16550a_init(uintptr_t base, uint32_t clock_hz, uint32_t baud)
{
    uint32_t div = (clock_hz + 8 * baud) / (16 * baud);

    hal_write8(base + IER, 0x00);           /* no interrupts */
    hal_write8(base + LCR, LCR_DLAB);
    hal_write8(base + DLL, div & 0xff);
    hal_write8(base + DLM, (div >> 8) & 0xff);
    hal_write8(base + LCR, LCR_8N1);
    hal_write8(base + FCR, 0x01);           /* enable FIFO */
}

void ns16550a_putc(uintptr_t base, char c)
{
    while (!(hal_read8(base + LSR) & LSR_THRE))
        ;
    hal_write8(base + THR, (uint8_t)c);
}

void ns16550a_puts(uintptr_t base, const char *s)
{
    for (; *s; s++)
        ns16550a_putc(base, *s);
}

char ns16550a_getc(uintptr_t base)
{
    while (!(hal_read8(base + LSR) & LSR_DR))
        ;
    return (char)hal_read8(base + RBR);
}
