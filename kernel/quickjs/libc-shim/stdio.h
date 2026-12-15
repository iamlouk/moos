#ifdef __cplusplus
extern "C" {
#endif
#pragma once
#include <stddef.h>
#include <stdarg.h>
int snprintf(char *, size_t, const char *, ...);
int vsnprintf(char *, size_t, const char *, va_list);
int sscanf(const char *, const char *, ...);
int printf(const char *, ...);
typedef struct _IO_FILE FILE;
extern FILE *stdout, *stderr, *stdin;
int putchar(int);
int vfprintf(FILE *, const char *, va_list);
int fprintf(FILE *, const char *, ...);
int fflush(FILE *);
#ifdef __cplusplus
}
#endif
