/* Pre-console boot output ("earlycon"): prints before the uart driver
 * is up. Arch backends: rv64 = SBI console_putchar (needs OpenSBI),
 * arm64 = qemu semihosting SYS_WRITE0 (needs -semihosting, TCG only —
 * hvf does not implement semihosting).
 * Enabled per boot dtb: /chosen moos,earlycon = "sbi" | "semihosting".
 */
#ifndef EARLYCON_H
#define EARLYCON_H

#include "dtb.h"
#ifdef __cplusplus
namespace moos {

void earlycon_init(const struct dtb_node *root);
void earlycon_puts(const char *s);

} /* namespace moos */
#endif

#endif /* EARLYCON_H */
