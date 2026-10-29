/* Kernel-only helpers; the freestanding libc bits live in the shared
 * moosk/string.h (lib/moosk/string.c). */
#ifndef UTIL_H
#define UTIL_H

#include <stdint.h>

#include <moosk/string.h>
#ifdef __cplusplus
namespace moos {

/* decimal parse, 0 on success */
int u32_parse(const char *s, uint32_t *out);

} /* namespace moos */
#endif

#endif /* UTIL_H */
