/* moosk sshd shim: stdlib.h */
#ifndef SHIM_STDLIB_H
#define SHIM_STDLIB_H
#ifdef __cplusplus
extern "C" {
#endif
#include <stddef.h>
void *malloc(size_t n);
void *calloc(size_t n, size_t m);
void *realloc(void *p, size_t n);
void free(void *p);
void abort(void);
void exit(int code);
void _exit(int code);
int abs(int x);
long labs(long x);
long strtol(const char *s, char **endp, int base);
unsigned long strtoul(const char *s, char **endp, int base);
double strtod(const char *s, char **endp);
long atol(const char *s);
int atoi(const char *s);
char *getenv(const char *name);
int putenv(char *string);
#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1
#ifdef __cplusplus
}
#endif
#endif
