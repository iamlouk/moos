#ifdef __cplusplus
extern "C" {
#endif
#pragma once
#include <stddef.h>
/* the moosk buddy allocator exports these with C++ linkage (mangled) —
 * kernel/quickjs/libc-shim.cc defines the C symbols forwarding to them, so
 * C++ TUs must not see these declarations (they would clash with alloc.hh) */
#ifndef __cplusplus
void *malloc(size_t);
void free(void *);
void *calloc(size_t, size_t);
void *realloc(void *, size_t);
#endif
void abort(void) __attribute__((noreturn));
void qsort(void *, size_t, size_t, int (*)(const void *, const void *));
double strtod(const char *, char **);
long strtol(const char *, char **, int);
unsigned long strtoul(const char *, char **, int);
int abs(int);
long labs(long);
#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1
#ifdef __cplusplus
}
#endif
