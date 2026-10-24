/* Freestanding string bits. */
#ifndef UTIL_H
#define UTIL_H

#include <stddef.h>

size_t strlen(const char *s);
int strcmp(const char *a, const char *b);
int strncmp(const char *a, const char *b, size_t n);
void *memset(void *dst, int c, size_t n);
void *memcpy(void *dst, const void *src, size_t n);

/* decimal parse, 0 on success */
int u32_parse(const char *s, uint32_t *out);

#endif /* UTIL_H */
