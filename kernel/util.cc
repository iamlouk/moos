/* Kernel-only helpers on top of the shared freestanding libc bits
 * (moosk/string.h + lib/moosk/string.c, compiled into the kernel). */
#include <stdint.h>

#include "moosk/moosk.hh"
#include "printk.hh"
#include "util.hh"
namespace moos {

int u32_parse(moosk::strref s, uint32_t *out) {
  uint32_t v = 0;
  if (s.empty())
    return -1;
  for (unsigned i = 0; i < s.size(); i++) {
    unsigned d = (unsigned)s[i] - '0';
    if (d > 9)
      return -1;
    if (v > (0xffffffffu - d) / 10)
      return -1;
    v = v * 10 + d;
  }
  *out = v;
  return 0;
}
} /* namespace moos */

/* strong override of the shared container OOM hook (moosk/new.cc has the
 * weak trap): a grow that cannot be served is a named kernel panic, never a
 * silent write through a NULL allocation */
[[noreturn]] void moosk_oom_violation(unsigned long bytes) {
  moos::panic("moosk: out of memory growing a container by %lu bytes\n", bytes);
}
