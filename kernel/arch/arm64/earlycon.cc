/* PL011 polling earlycon. This is the PANIC path, so it must work on
 * every accelerator: the previous backend was qemu semihosting
 * (hlt #0xF000), which hvf does not implement — under hvf a panic
 * printed NOTHING and the machine simply stopped, so every arm64 panic
 * looked like a silent hang with a half-written console line.
 *
 * The base is hardcoded: qemu virt is the only arm64 target and its
 * pl011 sits at 0x9000000. The real console re-derives it from the dtb
 * (platform_uart_base) once the driver is up. */
#include <stdint.h>

#include "moosk.hh"

namespace moos {
namespace {

enum : uintptr_t {
  DR = 0x00,
  FR = 0x18,
  CR = 0x30,
};

constexpr uintptr_t PL011_BASE = 0x9000000; /* qemu virt */
constexpr uint32_t FR_TXFF = 0x20;
constexpr uint32_t CR_UARTEN_TXE_RXE = 0x301;

inline uint32_t rd(uintptr_t a) { return *(volatile uint32_t *)a; }
inline void wr(uintptr_t a, uint32_t v) { *(volatile uint32_t *)a = v; }

} // namespace

void arch_earlycon_puts(moosk::strref s) {
  /* pre-console boot: the driver has not run yet, so bring the uart up
   * ourselves (console_init reconfigures it properly afterwards) */
  if (!(rd(PL011_BASE + CR) & 0x1))
    wr(PL011_BASE + CR, CR_UARTEN_TXE_RXE);
  for (unsigned i = 0; i < s.size(); i++) {
    while (rd(PL011_BASE + FR) & FR_TXFF)
      ;
    wr(PL011_BASE + DR, (uint8_t)s[i]);
  }
}

} /* namespace moos */
