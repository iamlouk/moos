/* NS16550A UART driver, port-I/O flavor (x86 pc). */
#ifndef NS16550A_PIO_H
#define NS16550A_PIO_H

#include <stdint.h>

#include "console.h"

extern const struct uart_ops ns16550a_pio_uart_ops;

#endif /* NS16550A_PIO_H */
