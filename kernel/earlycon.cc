#include <stdbool.h>

#include "dtb.hh"
#include "earlycon.hh"
#include "util.hh"
namespace moos {

/* arch backend, arch/$(ARCH)/earlycon.c */
void arch_earlycon_puts(moosk::strref s);

static bool enabled;
/* the selected backend name (aarch64: "pl011" default, "host-console" in
 * host userspace); read by the arch backend */
moosk::strref earlycon_backend = moosk::strref();

/* The earlycon is the PANIC path, so it is ON BY DEFAULT and
 * /chosen moos,earlycon only SELECTS the backend. It used to be an
 * enabler, which meant a dtb without the property — QEMU's built-in one,
 * for instance — booted fine and then printed nothing at all on a panic:
 * the exact silent wedge this kernel refuses to have. A missing or
 * unrecognised value now falls back to the arch default instead of
 * disabling the path. */
void earlycon_init(const struct dtb_node *root) {
  const struct dtb_node *chosen = dtb_get_child(root, "chosen");
  const struct dtb_prop *p =
      chosen ? dtb_get_prop(chosen, "moos,earlycon") : NULL;
  moosk::strref name = dtb_prop_str(p); /* empty when absent */

#if defined(__riscv)
  (void)name; /* SBI console is always there under OpenSBI */
  enabled = true;
#elif defined(__aarch64__)
  /* "pl011": poll the uart directly (works on hvf AND tcg). The old
   * "semihosting" backend is TCG-only, so panics were invisible under
   * hvf — do not bring it back. pl011 is the QEMU default; "host-console"
   * selects the host runner's console device (host userspace only). */
  enabled = name.empty() || name == "pl011" || name == "host-console";
  earlycon_backend = name;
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
