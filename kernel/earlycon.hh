/* Pre-console boot output ("earlycon"): prints before the uart driver
 * is up. Arch backends: rv64 = SBI console_putchar (needs OpenSBI),
 * arm64 = direct pl011 polling (works on hvf and tcg); the old
 * semihosting backend was TCG-only, so panics were invisible on hvf.
 * Enabled per boot dtb: /chosen moos,earlycon = "sbi" | "pl011".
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

} /* namespace moos */

#endif /* EARLYCON_H */
