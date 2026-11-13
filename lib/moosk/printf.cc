/* moosk printf core: emit-callback formatter, shared by the kernel
 * (printk) and the userspace lib (moosk_printf). */
#include <stdarg.h>
#include <stdint.h>

#include "moosk/printf.hh"
#include "moosk.hh" /* moosk::strarg (%v) */

struct sbuf {
  char *p;
  char *end; /* cap-1: room for the NUL is kept in reserve */
};

static void sb_emit(void *arg, char c) {
  struct sbuf *sb = (struct sbuf *)arg;
  if (sb->p < sb->end)
    *sb->p++ = c;
}

int moosk_vsnprintf(char *buf, size_t cap, const char *fmt, va_list ap) {
  if (!cap)
    return 0;
  struct sbuf sb = {.p = buf, .end = buf + cap - 1};
  moosk_vprintf(sb_emit, &sb, fmt, ap);
  *sb.p = 0;
  return (int)(sb.p - buf);
}

int moosk_snprintf(char *buf, size_t cap, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int n = moosk_vsnprintf(buf, cap, fmt, ap);
  va_end(ap);
  return n;
}

static void emit_str(void (*out)(void *arg, char c), void *oarg,
                     const char *s) {
  for (const char *p = s ? s : "(null)"; *p; p++)
    out(oarg, *p);
}

static void putnum(void (*out)(void *arg, char c), void *oarg,
                   unsigned long long v, unsigned base, int upper, int width,
                   char pad) {
  char buf[32];
  unsigned n = 0;

  if (!v)
    buf[n++] = '0';
  while (v) {
    unsigned d = (unsigned)(v % base);
    buf[n++] = d < 10 ? (char)('0' + d) : (char)((upper ? 'A' : 'a') + d - 10);
    v /= base;
  }
  for (int i = (int)n; i < width; i++)
    out(oarg, pad);
  while (n)
    out(oarg, buf[--n]);
}

void moosk_vprintf(void (*out)(void *arg, char c), void *oarg, const char *fmt,
                   va_list ap) {
  while (*fmt) {
    if (*fmt != '%') {
      out(oarg, *fmt++);
      continue;
    }
    fmt++;

    char pad = ' ';
    int width = 0;
    if (*fmt == '0') {
      pad = '0';
      fmt++;
    }
    while (*fmt >= '0' && *fmt <= '9')
      width = width * 10 + (*fmt++ - '0');

    int big = 0;
    while (*fmt == 'l' || *fmt == 'z' || *fmt == 'h') {
      if (*fmt != 'h')
        big = 1;
      fmt++;
    }

    switch (*fmt) {
    case '%':
      out(oarg, '%');
      break;
    case 'c':
      out(oarg, (char)va_arg(ap, int));
      break;
    case 's': {
      const char *s = va_arg(ap, const char *);
      emit_str(out, oarg, s);
      break;
    }
    case 'v': {
      moosk::strarg a = va_arg(ap, moosk::strarg);
      if (a.ptr)
        for (unsigned i = 0; i < a.len; i++)
          out(oarg, a.ptr[i]);
      break;
    }
    case 'd':
    case 'i': {
      long long v = big ? va_arg(ap, long long) : va_arg(ap, int);
      unsigned long long u;
      if (v < 0) {
        out(oarg, '-');
        u = (unsigned long long)(-(v + 1)) + 1;
      } else {
        u = (unsigned long long)v;
      }
      putnum(out, oarg, u, 10, 0, width, pad);
      break;
    }
    case 'u':
      putnum(out, oarg,
             big ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned), 10, 0,
             width, pad);
      break;
    case 'x':
      putnum(out, oarg,
             big ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned), 16, 0,
             width, pad);
      break;
    case 'X':
      putnum(out, oarg,
             big ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned), 16, 1,
             width, pad);
      break;
    case 'p':
      emit_str(out, oarg, "0x");
      putnum(out, oarg, (unsigned long)va_arg(ap, void *), 16, 0, 0, '0');
      break;
    default:
      out(oarg, '%');
      if (*fmt)
        out(oarg, *fmt);
      break;
    }
    fmt++;
  }
}
