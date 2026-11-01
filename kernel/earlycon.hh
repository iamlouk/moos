/* Pre-console boot output ("earlycon"): prints before the uart driver
 * is up. Arch backends: rv64 = SBI console_putchar (needs OpenSBI),
 * arm64 = qemu semihosting SYS_WRITE0 (needs -semihosting, TCG only —
 * hvf does not implement semihosting).
 * Enabled per boot dtb: /chosen moos,earlycon = "sbi" | "semihosting".
 */
#ifndef EARLYCON_H
#define EARLYCON_H

#include "dtb.hh"
namespace moos {

void earlycon_init(const struct dtb_node *root);
void earlycon_puts(const char *s);
/* arch backend init (x86_64 COM1; others need none) */
void arch_earlycon_init(void);

} /* namespace moos */

#endif /* EARLYCON_H */
