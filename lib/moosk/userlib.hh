/* moosk user-space support library: freestanding libc helpers plus a
 * pow-2 buddy allocator (malloc/free). Link as libmoosk.a. */
#ifndef MOOSK_USERLIB_HH
#define MOOSK_USERLIB_HH

#include <stddef.h>

/* libc helpers: shared declarations (kernel + userspace) */
#include "moosk/string.hh"
/* moosk::strref: every string crossing an API boundary is (ptr, len) */
#include "moosk.hh"

/* fd-1 output helpers (user-space only, userio.cc) */
void moosk_puts(moosk::strref s);
void moosk_puti(long v);
void moosk_printf(const char *fmt, ...);

/* bounded sprintf (shared kernel/user, printf.cc) */
#include "moosk/printf.hh"

/* pow-2 buddy allocator (shared kernel/user, see moosk/alloc.hh) */
#include "moosk/alloc.hh"

#endif /* MOOSK_USERLIB_HH */
