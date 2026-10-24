/* NS16550A UART — polling mode, no interrupts yet. */
#ifndef NS16550A_H
#define NS16550A_H

#include <stdint.h>

void ns16550a_init(uintptr_t base, uint32_t clock_hz, uint32_t baud);
void ns16550a_putc(uintptr_t base, char c);
void ns16550a_puts(uintptr_t base, const char *s);
char ns16550a_getc(uintptr_t base);

#endif /* NS16550A_H */
