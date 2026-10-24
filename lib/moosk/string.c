#include "moosk.h"

void *memset(void *dst, int c, size_t n) {
  unsigned char *d = dst;
  while (n--)
    *d++ = (unsigned char)c;
  return dst;
}

void *memcpy(void *dst, const void *src, size_t n) {
  unsigned char *d = dst;
  const unsigned char *s = src;
  while (n--)
    *d++ = *s++;
  return dst;
}

void *memmove(void *dst, const void *src, size_t n) {
  unsigned char *d = dst;
  const unsigned char *s = src;
  if (d < s) {
    while (n--)
      *d++ = *s++;
  } else if (d > s) {
    d += n;
    s += n;
    while (n--)
      *--d = *--s;
  }
  return dst;
}

int memcmp(const void *a, const void *b, size_t n) {
  const unsigned char *x = a, *y = b;
  for (size_t i = 0; i < n; i++) {
    if (x[i] != y[i])
      return (int)x[i] - (int)y[i];
  }
  return 0;
}

size_t strlen(const char *s) {
  const char *p = s;
  while (*p)
    p++;
  return (size_t)(p - s);
}

size_t strnlen(const char *s, size_t max) {
  size_t n = 0;
  while (n < max && s[n])
    n++;
  return n;
}

int strcmp(const char *a, const char *b) {
  while (*a && *a == *b) {
    a++;
    b++;
  }
  return (int)(unsigned char)*a - (int)(unsigned char)*b;
}

int strncmp(const char *a, const char *b, size_t n) {
  for (size_t i = 0; i < n; i++) {
    if (a[i] != b[i] || !a[i])
      return (int)(unsigned char)a[i] - (int)(unsigned char)b[i];
  }
  return 0;
}

/* fd-1 output helpers for tiny guest programs */
#include "moosk/syscall.h"

void moosk_puts(const char *s) { moosk_write(1, s, strlen(s)); }

void moosk_puti(long v) {
  char buf[24];
  unsigned n = 0;
  unsigned long u = v < 0 ? (unsigned long)-(v + 1) + 1 : (unsigned long)v;
  if (v < 0)
    moosk_puts("-");
  if (!u)
    buf[n++] = '0';
  while (u) {
    buf[n++] = (char)('0' + u % 10);
    u /= 10;
  }
  char rev[sizeof(buf)];
  for (unsigned i = 0; i < n; i++)
    rev[i] = buf[n - 1 - i];
  moosk_write(1, rev, n);
}

/* moosk_printf: formatted write to fd 1 via the shared printf core */
#include <stdarg.h>

#include "moosk/printf.h"

#define PBUF 128

static char pbuf[PBUF];
static unsigned plen;

static void pflush(void) {
  if (plen) {
    moosk_write(1, pbuf, plen);
    plen = 0;
  }
}

static void pemit(void *arg, char c) {
  (void)arg;
  pbuf[plen++] = c;
  if (plen == PBUF)
    pflush();
}

void moosk_printf(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  moosk_vprintf(pemit, NULL, fmt, ap);
  va_end(ap);
  pflush();
}
