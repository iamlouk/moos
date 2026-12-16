/* Pre-console boot output ("earlycon"): prints before the uart driver
 * is up. Arch backends: rv64 = SBI console_putchar (needs OpenSBI),
 * arm64 = direct pl011 polling (works on hvf and tcg); the old
 * semihosting backend was TCG-only, so panics were invisible on hvf.
 * ALWAYS enabled — this is the panic path, and a panic that prints
 * nothing is a silent wedge. /chosen moos,earlycon only selects the
 * backend ("sbi" | "pl011"); absent or unrecognised means the arch
 * default, so a foreign dtb (QEMU's built-in one) still panics loudly.
 */
#ifndef EARLYCON_H
#define EARLYCON_H

#include "dtb.hh"
#include "moosk.hh"

namespace moos {

void earlycon_init(const struct dtb_node *root);
void earlycon_puts(moosk::strref s);
/* arch backend init (x86_64 COM1; others need none) */
void arch_earlycon_init(void);
/* the /chosen moos,earlycon backend name (empty = arch default) */
extern moosk::strref earlycon_backend;

} /* namespace moos */

#endif /* EARLYCON_H */
