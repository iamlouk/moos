/* moosk c-shim: string.h — base mem/str fns (memcpy, strlen, strcmp, ...) are
 * provided by lib/moosk/string.cc; the shim adds the rest */
#ifndef MOOSK_CMOOSK_CSHIM_STRING_H
#define MOOSK_CMOOSK_CSHIM_STRING_H
#ifdef __cplusplus
extern "C" {
#endif
#include <stddef.h>
void *memcpy(void *dst, const void *src, size_t n);
void *memmove(void *dst, const void *src, size_t n);
void *memset(void *dst, int c, size_t n);
int memcmp(const void *a, const void *b, size_t n);
size_t strlen(const char *s);
char *strcpy(char *dst, const char *src);
char *strncpy(char *dst, const char *src, size_t n);
char *strcat(char *dst, const char *src);
char *strncat(char *dst, const char *src, size_t n);
int strcmp(const char *a, const char *b);
int strncmp(const char *a, const char *b, size_t n);
int strcasecmp(const char *a, const char *b);
int strncasecmp(const char *a, const char *b, size_t n);
char *strchr(const char *s, int c);
char *strrchr(const char *s, int c);
char *strstr(const char *hay, const char *needle);
char *strdup(const char *s);
char *strerror(int errnum);
void *memchr(const void *p, int c, size_t n);
size_t strcspn(const char *s, const char *reject);
size_t strspn(const char *s, const char *accept);
char *strtok(char *s, const char *delim);
#ifdef __cplusplus
}
#endif
#endif
