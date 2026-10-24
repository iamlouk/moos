/* moosk user-space support library: freestanding libc helpers plus a
 * pow-2 buddy allocator (malloc/free). Link as libmoosk.a. */
#ifndef MOOSK_USERLIB_H
#define MOOSK_USERLIB_H

#include <stddef.h>

/* libc helpers */
void *memset(void *dst, int c, size_t n);
void *memcpy(void *dst, const void *src, size_t n);
void *memmove(void *dst, const void *src, size_t n);
int memcmp(const void *a, const void *b, size_t n);
size_t strlen(const char *s);
size_t strnlen(const char *s, size_t max);
int strcmp(const char *a, const char *b);
int strncmp(const char *a, const char *b, size_t n);

/* fd-1 output helpers */
void moosk_puts(const char *s);
void moosk_puti(long v);
void moosk_printf(const char *fmt, ...);

/* pow-2 buddy allocator (shared kernel/user, see moosk/alloc.h) */
#include <moosk/alloc.h>

#endif /* MOOSK_USERLIB_H */
