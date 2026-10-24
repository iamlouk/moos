#include <stdint.h>

#include "util.h"

size_t strlen(const char *s) {
  const char *p = s;
  while (*p)
    p++;
  return (size_t)(p - s);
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

int u32_parse(const char *s, uint32_t *out) {
  uint32_t v = 0;
  if (!*s)
    return -1;
  for (; *s; s++) {
    unsigned d = (unsigned)*s - '0';
    if (d > 9)
      return -1;
    if (v > (0xffffffffu - d) / 10)
      return -1;
    v = v * 10 + d;
  }
  *out = v;
  return 0;
}
