/* x86_64 earlycon: COM1 polling outb/inb — no locks, no console object,
 * no interrupts: the one output path that works from ANY context,
 * including panic() (the regular console path sleeps and must never be
 * reached from a panic). */
#include "earlycon.hh"

namespace moos {

static inline void outb(uint16_t port, uint8_t v) {
  __asm__ volatile("outb %0, %1" : : "a"(v), "Nd"(port));
}
static inline uint8_t inb(uint16_t port) {
  uint8_t v;
  __asm__ volatile("inb %1, %0" : "=a"(v) : "Nd"(port));
  return v;
}

#define COM1 0x3f8
static bool com1_ok;

void arch_earlycon_init(void) {
  outb(COM1 + 1, 0x00); /* no interrupts */
  outb(COM1 + 3, 0x80); /* DLAB */
  outb(COM1 + 0, 0x01); /* 115200 */
  outb(COM1 + 1, 0x00);
  outb(COM1 + 3, 0x03); /* 8N1 */
  outb(COM1 + 2, 0xc7);
  outb(COM1 + 4, 0x0b);
  com1_ok = true;
}

void arch_earlycon_puts(moosk::strref s) {
  if (!com1_ok)
    return;
  for (unsigned i = 0; i < s.size(); i++) {
    while (!(inb(COM1 + 5) & 0x20)) /* THR empty */
      ;
    outb(COM1, (uint8_t)s[i]);
  }
}

} /* namespace moos */
