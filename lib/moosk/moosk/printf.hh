/* moosk printf core — shared between kernel and userspace.
 * Emit-callback based; supports %d %i %u %x %X %p %s %c with l/ll/z/h
 * length flags and 0-padded width.
 *
 * %v is the length-prefixed string conversion: it consumes a single
 * moosk::strarg (ptr, len) argument and emits exactly len bytes, so a
 * moosk::string can be printed without a NUL-terminated copy. */
#ifndef MOOSK_PRINTF_H
#define MOOSK_PRINTF_H

#include <stdarg.h>
#include <stddef.h>

namespace moosk {
struct strarg;
}

void moosk_vprintf(void (*emit)(void *arg, char c), void *arg, const char *fmt,
                   va_list ap);

/* bounded sprintf: always NUL-terminates, returns chars written */
int moosk_snprintf(char *buf, size_t cap, const char *fmt, ...);
int moosk_vsnprintf(char *buf, size_t cap, const char *fmt, va_list ap);

#endif /* MOOSK_PRINTF_H */
