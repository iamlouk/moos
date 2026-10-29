/* Freestanding string/mem helpers, shared by kernel and userspace
 * (lib/moosk/string.c is compiled into both; the alloc/printf shape). */
#ifndef MOOSK_STRING_H
#define MOOSK_STRING_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

void *memset(void *dst, int c, size_t n);
void *memcpy(void *dst, const void *src, size_t n);
void *memmove(void *dst, const void *src, size_t n);
int memcmp(const void *a, const void *b, size_t n);
size_t strlen(const char *s);
size_t strnlen(const char *s, size_t max);
int strcmp(const char *a, const char *b);
int strncmp(const char *a, const char *b, size_t n);

#ifdef __cplusplus
}
#endif

#endif /* MOOSK_STRING_H */
