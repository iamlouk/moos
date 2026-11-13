#include <stdbool.h>

#include "dtb.hh"
#include "earlycon.hh"
#include "util.hh"
namespace moos {

/* arch backend, arch/$(ARCH)/earlycon.c */
void arch_earlycon_puts(moosk::strref s);

static bool enabled;

void earlycon_init(const struct dtb_node *root) {
  const struct dtb_node *chosen = dtb_get_child(root, "chosen");
  const struct dtb_prop *p =
      chosen ? dtb_get_prop(chosen, "moos,earlycon") : NULL;
  if (!p)
    return;

  moosk::strref name = dtb_prop_str(p);
#if defined(__riscv)
  (void)name; /* SBI console is always there under OpenSBI */
  enabled = true;
#elif defined(__aarch64__)
  /* "pl011": poll the uart directly (works on hvf AND tcg). The old
   * "semihosting" backend is TCG-only, so panics were invisible under
   * hvf — do not bring it back. */
  if (name == "pl011")
    enabled = true;
#else
  (void)name;
  arch_earlycon_init(); /* COM1 polling: the panic path */
  enabled = true;
#endif
}

void earlycon_puts(moosk::strref s) {
  if (enabled)
    arch_earlycon_puts(s);
}
} /* namespace moos */
