/* Kernel-only helpers on top of the shared freestanding libc bits
 * (moosk/string.h + lib/moosk/string.c, compiled into the kernel). */
#include <stdint.h>

#include "util.hh"
namespace moos {

int u32_parse(const char *s, uint32_t *out) {
  uint32_t v = 0;
  if (!*s)
    return -1;
  for (; *s; s++) {
    unsigned d = (unsigned)*s - '0';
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
