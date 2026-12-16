/* moosk c-shim: stdio.h — FILE is a thin wrapper over a shim fd (posix.cc);
 * deps that only print (quickjs) use the FILE* opaquely */
#ifndef MOOSK_CMOOSK_CSHIM_STDIO_H
#define MOOSK_CMOOSK_CSHIM_STDIO_H
#ifdef __cplusplus
extern "C" {
#endif
#include <stddef.h>
#include <stdarg.h>
#define EOF (-1)
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
typedef struct moos_cshim_FILE {
  int fd;
  int own;
} FILE;
extern FILE *stdin, *stdout, *stderr;
FILE *fopen(const char *path, const char *mode);
FILE *fdopen(int fd, const char *mode);
int fclose(FILE *f);
size_t fread(void *ptr, size_t size, size_t nmemb, FILE *f);
size_t fwrite(const void *ptr, size_t size, size_t nmemb, FILE *f);
int fflush(FILE *f);
int fgetc(FILE *f);
char *fgets(char *s, int size, FILE *f);
int fputc(int c, FILE *f);
int putchar(int c);
int printf(const char *fmt, ...);
int fprintf(FILE *f, const char *fmt, ...);
int vfprintf(FILE *f, const char *fmt, va_list ap);
int snprintf(char *str, size_t size, const char *fmt, ...);
int vsnprintf(char *str, size_t size, const char *fmt, va_list ap);
int sscanf(const char *str, const char *fmt, ...);
int ferror(FILE *f);
void perror(const char *s);
int fileno(FILE *f);
#ifdef __cplusplus
}
#endif
#endif
