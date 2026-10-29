/* qemu semihosting SYS_WRITE0 (x0 = 0x04): writes the NUL-terminated
 * string at x1 to the host console. TCG only; hvf has no semihosting. */
#include <stdint.h>

namespace moos {
void arch_earlycon_puts(const char *s) {
  register long x0 __asm__("x0") = 0x04;
  register long x1 __asm__("x1") = (long)s;
  __asm__ volatile("hlt #0xF000" : : "r"(x0), "r"(x1) : "memory");
}

} /* namespace moos */
