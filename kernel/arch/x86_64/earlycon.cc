/* x86_64 earlycon: none — the boot uart is up within microseconds of
 * kmain (fw_cfg dtb read + probe), so there is no pre-uart window that
 * needs a console (no OpenSBI, no semihosting). The earlycon dtb
 * property is simply never matched on this arch. */
#include "earlycon.hh"

extern "C" namespace moos {
void arch_earlycon_puts(const char *s) { (void)s; }

} /* namespace moos */
