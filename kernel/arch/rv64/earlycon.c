/* SBI legacy console: ecall CONSOLE_PUTCHAR(0x01), a0 = char. */
#include <stdint.h>

void arch_earlycon_puts(const char *s) {
  while (*s) {
    register unsigned long a0 __asm__("a0") = (unsigned char)*s++;
    register unsigned long a7 __asm__("a7") = 0x01;
    __asm__ volatile("ecall" : "+r"(a0) : "r"(a7) : "memory");
  }
}
