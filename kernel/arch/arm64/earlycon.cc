/* Polling earlycon. This is the PANIC path, so it must work on every
 * accelerator: the previous backend was qemu semihosting (hlt #0xF000),
 * which hvf does not implement — under hvf a panic printed NOTHING and
 * the machine simply stopped, so every arm64 panic looked like a silent
 * hang with a half-written console line.
 *
 * Backend: "pl011" (default) pokes the qemu-virt pl011 at 0x9000000;
 * "host-console" (host runner, host userspace only) pokes the device at
 * the dtb "moos,host-console" node's base, which the runner emulates onto
 * host stdin/stdout. The real console re-derives the base from the dtb
 * (platform_uart_base) once the driver is up. */
#include <stdint.h>

#include "dtb.hh"
#include "earlycon.hh"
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

uintptr_t earlycon_base(void) {
  if (earlycon_backend == "host-console") {
    const dtb_node *n = dtb_find_compatible(dtb_root(), "moos,host-console");
    const dtb_prop *reg = n ? dtb_get_prop(n, "reg") : NULL;
    if (reg)
      return (uintptr_t)dtb_prop_u64(reg, 0);
  }
  return PL011_BASE;
}

} // namespace

void arch_earlycon_puts(moosk::strref s) {
  uintptr_t base = earlycon_base();
  /* pre-console boot: the driver has not run yet, so bring the uart up
   * ourselves (console_init reconfigures it properly afterwards) */
  if (!(rd(base + CR) & 0x1))
    wr(base + CR, CR_UARTEN_TXE_RXE);
  for (unsigned i = 0; i < s.size(); i++) {
    while (rd(base + FR) & FR_TXFF)
      ;
    wr(base + DR, (uint8_t)s[i]);
  }
}

} /* namespace moos */
