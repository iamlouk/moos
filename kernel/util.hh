/* Kernel-only helpers; the freestanding libc bits live in the shared
 * moosk/string.h (lib/moosk/string.c). */
#ifndef UTIL_H
#define UTIL_H

#include <stdint.h>

#include "moosk.hh" /* moosk::strref */
#include "moosk/string.hh"
namespace moos {

/* decimal parse of a whole strref, 0 on success */
int u32_parse(moosk::strref s, uint32_t *out);

} /* namespace moos */

#endif /* UTIL_H */
