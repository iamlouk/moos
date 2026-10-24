/* moosk user-space support library: freestanding libc helpers plus a
 * pow-2 buddy allocator (malloc/free). Link as libmoosk.a. */
#ifndef MOOSK_USERLIB_H
#define MOOSK_USERLIB_H

#include <stddef.h>

/* libc helpers: shared declarations (kernel + userspace) */
#include <moosk/string.h>

/* fd-1 output helpers (user-space only, userio.c) */
void moosk_puts(const char *s);
void moosk_puti(long v);
void moosk_printf(const char *fmt, ...);

/* bounded sprintf (shared kernel/user, printf.c) */
#include <moosk/printf.h>

/* pow-2 buddy allocator (shared kernel/user, see moosk/alloc.h) */
#include <moosk/alloc.h>

#endif /* MOOSK_USERLIB_H */
