/* kernel/quickjs/libc-shim.cc — the libc/stdio/time/pthread surface the
 * vendored QuickJS core (deps/quickjs C sources, compiled against the
 * libc-shim headers) references. Allocation goes to the moosk buddy
 * allocator (so MOOSK_DEBUG
 * heap tracking sees JS allocations); time is moosk uptime (UTC-only, no
 * RTC in the kernel); pthread is a no-op set because the BKL serializes
 * everything a JS task can do.
 *
 * The vendored objects are compiled with -I kernel/quickjs/libc-shim, so
 * their <time.h> etc. are the shim headers; this file includes them by
 * relative path to get the exact same declarations.
 */
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>

#include "libc-shim/errno.h"
#include "libc-shim/math.h"
#include "libc-shim/stdio.h"
#include "libc-shim/stdlib.h"
#include "libc-shim/string.h"
#include "libc-shim/sys/time.h"
#include "libc-shim/time.h"
#include "libc-shim/pthread.h"

#include "moosk/moosk.hh"
#include "printk.hh"
#include "time.hh"

/* the moosk buddy allocator (lib/moosk/alloc.cc) exports these with C++
 * linkage (mangled names); the vendored C code needs C symbols, so forward
 * via asm labels (alloc.hh must NOT be included here — its C++-linkage
 * malloc would clash with the extern "C" definitions below) */
void *moosk_cpp_malloc(size_t n) asm("_Z6mallocm");
void moosk_cpp_free(void *p) asm("_Z4freePv");
void *moosk_cpp_calloc(size_t n, size_t m) asm("_Z6callocmm");

extern "C" {

int errno;

void *malloc(size_t n) { return moosk_cpp_malloc(n); }
void free(void *p) { moosk_cpp_free(p); }
void *calloc(size_t n, size_t m) { return moosk_cpp_calloc(n, m); }

void abort(void) { moos::panic("quickjs shim: abort()"); }

int abs(int x) { return x < 0 ? -x : x; }
long labs(long x) { return x < 0 ? -x : x; }

void *memchr(const void *p, int c, size_t n) {
  const uint8_t *b = (const uint8_t *)p;
  for (size_t i = 0; i < n; i++)
    if (b[i] == (uint8_t)c)
      return (void *)(b + i);
  return NULL;
}

char *strrchr(const char *s, int c) {
  const char *last = NULL;
  for (; *s; s++)
    if (*s == (char)c)
      last = s;
  return (char *)last;
}

/* moosk's buddy allocator stores a 16-byte header (order first) below every
 * malloc'd pointer and blocks are 1<<order bytes (lib/moosk/alloc.cc) —
 * that is the usable size realloc needs to copy. */
#define BUDDY_HDR 16
#define BUDDY_ORDER_MAX 40

void *realloc(void *p, size_t n) {
  if (!p)
    return malloc(n);
  if (!n) {
    free(p);
    return NULL;
  }
  uint32_t order = *(const uint32_t *)((const uint8_t *)p - BUDDY_HDR);
  size_t old = 0;
  if (order <= BUDDY_ORDER_MAX)
    old = ((size_t)1 << order) - BUDDY_HDR;
  void *q = malloc(n);
  if (!q)
    return NULL;
  if (old)
    memcpy(q, p, old < n ? old : n);
  free(p);
  return q;
}

/* ---- the printf subset quickjs uses (%s %.*s %c %d %i %u %x %X %p, with
 * 0-pad/width/.* precision and l/ll/z/h length) — moosk's own printf lacks
 * precision, so format here ---- */

static void emit_n(char **out, size_t cap, size_t *len, char c) {
  if (*len + 1 < cap)
    (*out)[*len] = c;
  (*len)++;
}

static void emit_num(char **out, size_t cap, size_t *len, unsigned long long v,
                     unsigned base, int upper, int width, char pad) {
  char buf[32];
  unsigned n = 0;
  if (!v)
    buf[n++] = '0';
  while (v) {
    unsigned d = (unsigned)(v % base);
    buf[n++] = (char)(d < 10 ? '0' + d : (upper ? 'A' : 'a') + d - 10);
    v /= base;
  }
  for (int i = (int)n; i < width; i++)
    emit_n(out, cap, len, pad);
  while (n)
    emit_n(out, cap, len, buf[--n]);
}

int vsnprintf(char *buf, size_t cap, const char *fmt, va_list ap) {
  char *out = buf;
  size_t len = 0;
  while (*fmt) {
    if (*fmt != '%') {
      emit_n(&out, cap, &len, *fmt++);
      continue;
    }
    fmt++;
    char pad = ' ';
    int width = 0, prec = -1;
    if (*fmt == '0') {
      pad = '0';
      fmt++;
    }
    if (*fmt == '*') {
      width = va_arg(ap, int);
      if (width < 0)
        width = -width;
      fmt++;
    }
    while (*fmt >= '0' && *fmt <= '9')
      width = width * 10 + (*fmt++ - '0');
    if (*fmt == '.') {
      fmt++;
      if (*fmt == '*') {
        prec = va_arg(ap, int);
        fmt++;
      } else {
        prec = 0;
        while (*fmt >= '0' && *fmt <= '9')
          prec = prec * 10 + (*fmt++ - '0');
      }
    }
    int big = 0;
    while (*fmt == 'l' || *fmt == 'z' || *fmt == 'h') {
      if (*fmt != 'h')
        big = 1;
      fmt++;
    }
    switch (*fmt) {
    case '%':
      emit_n(&out, cap, &len, '%');
      break;
    case 'c':
      emit_n(&out, cap, &len, (char)va_arg(ap, int));
      break;
    case 's': {
      const char *s = va_arg(ap, const char *);
      if (!s)
        s = "(null)";
      size_t sl = 0;
      while (s[sl])
        sl++;
      if (prec >= 0 && (size_t)prec < sl)
        sl = (size_t)prec;
      for (int i = (int)sl; i < width; i++)
        emit_n(&out, cap, &len, pad);
      for (size_t i = 0; i < sl; i++)
        emit_n(&out, cap, &len, s[i]);
      break;
    }
    case 'd':
    case 'i': {
      long long v = big ? va_arg(ap, long long) : va_arg(ap, int);
      unsigned long long u;
      if (v < 0) {
        emit_n(&out, cap, &len, '-');
        u = (unsigned long long)(-(v + 1)) + 1;
      } else {
        u = (unsigned long long)v;
      }
      emit_num(&out, cap, &len, u, 10, 0, width, pad);
      break;
    }
    case 'u':
      emit_num(&out, cap, &len,
               big ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned), 10,
               0, width, pad);
      break;
    case 'x':
      emit_num(&out, cap, &len,
               big ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned), 16,
               0, width, pad);
      break;
    case 'X':
      emit_num(&out, cap, &len,
               big ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned), 16,
               1, width, pad);
      break;
    case 'p':
      emit_n(&out, cap, &len, '0');
      emit_n(&out, cap, &len, 'x');
      emit_num(&out, cap, &len, (unsigned long)va_arg(ap, void *), 16, 0, 0,
               '0');
      break;
    default:
      emit_n(&out, cap, &len, '%');
      if (*fmt)
        emit_n(&out, cap, &len, *fmt);
      break;
    }
    fmt++;
  }
  if (cap)
    buf[len < cap ? len : cap - 1] = '\0';
  return (int)len;
}

int snprintf(char *buf, size_t cap, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int n = vsnprintf(buf, cap, fmt, ap);
  va_end(ap);
  return n;
}

/* debug output goes to the kernel log (printk targets the boot console) */
static char g_stdio_buf[1024];

static int shim_vfprintf(FILE *f, const char *fmt, va_list ap) {
  (void)f;
  int n = vsnprintf(g_stdio_buf, sizeof(g_stdio_buf), fmt, ap);
  if (n > 0)
    moos::printk("%v", moosk::strarg{g_stdio_buf, (unsigned)n});
  return n;
}

int printf(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int n = shim_vfprintf(stdout, fmt, ap);
  va_end(ap);
  return n;
}
int fprintf(FILE *f, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int n = shim_vfprintf(f, fmt, ap);
  va_end(ap);
  return n;
}
int vfprintf(FILE *f, const char *fmt, va_list ap) {
  return shim_vfprintf(f, fmt, ap);
}
int putchar(int c) {
  char b = (char)c;
  moos::printk("%v", moosk::strarg{&b, 1});
  return c;
}
int fflush(FILE *f) {
  (void)f;
  return 0;
}

static char g_stdin_storage[8], g_stdout_storage[8], g_stderr_storage[8];
FILE *stdin = (FILE *)g_stdin_storage;
FILE *stdout = (FILE *)g_stdout_storage;
FILE *stderr = (FILE *)g_stderr_storage;

/* ---- time: moosk has only the uptime counter; treat boot as the epoch
 * (UTC only, localtime == gmtime) ---- */

#define SECS_PER_DAY 86400

struct tm *gmtime_r(const time_t *t, struct tm *tm) {
  long days = (long)(*t / SECS_PER_DAY);
  long rem = (long)(*t % SECS_PER_DAY);
  if (rem < 0) {
    rem += SECS_PER_DAY;
    days--;
  }
  /* civil-from-days (Howard Hinnant) */
  long z = days + 719468;
  long era = z / 146097;
  long doe = z - era * 146097;
  long yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
  long y = yoe + era * 400;
  long doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
  long mp = (5 * doy + 2) / 153;
  long d = doy - (153 * mp + 2) / 5 + 1;
  long m = mp + (mp < 10 ? 3 : -9);
  y += m <= 2;
  tm->tm_sec = (int)(rem % 60);
  tm->tm_min = (int)((rem / 60) % 60);
  tm->tm_hour = (int)(rem / 3600);
  tm->tm_mday = (int)d;
  tm->tm_mon = (int)(m - 1);
  tm->tm_year = (int)(y - 1900);
  tm->tm_wday = (int)((days + 4) % 7); /* 1970-01-01 was a Thursday */
  if (tm->tm_wday < 0)
    tm->tm_wday += 7;
  tm->tm_yday = (int)doy;
  tm->tm_isdst = 0;
  return tm;
}

struct tm *localtime_r(const time_t *t, struct tm *tm) {
  return gmtime_r(t, tm); /* no RTC / no timezones in moosk: UTC only */
}

time_t mktime(struct tm *tm) {
  long y = tm->tm_year + 1900L;
  long m = tm->tm_mon + 1;
  y -= m <= 2;
  long era = y / 400;
  long yoe = y - era * 400;
  long mp = m + (m > 2 ? -3 : 9);
  long doy = (153 * mp + 2) / 5 + tm->tm_mday - 1;
  long doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
  long days = era * 146097 + doe - 719468;
  return (time_t)(days * SECS_PER_DAY + tm->tm_hour * 3600 + tm->tm_min * 60 +
                  tm->tm_sec);
}

time_t time(time_t *t) {
  time_t v = (time_t)(moos::time_uptime_ms() / 1000);
  if (t)
    *t = v;
  return v;
}

double difftime(time_t a, time_t b) { return (double)a - (double)b; }

int clock_gettime(int clk, struct timespec *ts) {
  (void)clk; /* CLOCK_MONOTONIC and CLOCK_REALTIME are both uptime here */
  uint64_t ms = moos::time_uptime_ms();
  ts->tv_sec = (long)(ms / 1000);
  ts->tv_nsec = (long)(ms % 1000) * 1000000L;
  return 0;
}

int gettimeofday(struct timeval *tv, void *tz) {
  (void)tz;
  uint64_t ms = moos::time_uptime_ms();
  tv->tv_sec = (long)(ms / 1000);
  tv->tv_usec = (long)(ms % 1000) * 1000L;
  return 0;
}

/* ---- pthread: no-op stubs. A JS task runs under the BKL, so there is
 * nothing to actually lock; Atomics.wait degenerates to an immediate
 * "ok" return (documented in moos-quickjs.md) ---- */

int pthread_once(pthread_once_t *once, void (*init)(void)) {
  if (!*once) {
    *once = 1;
    init();
  }
  return 0;
}
int pthread_mutex_init(pthread_mutex_t *m, const void *a) {
  (void)m;
  (void)a;
  return 0;
}
int pthread_mutex_destroy(pthread_mutex_t *m) {
  (void)m;
  return 0;
}
int pthread_mutex_lock(pthread_mutex_t *m) {
  (void)m;
  return 0;
}
int pthread_mutex_unlock(pthread_mutex_t *m) {
  (void)m;
  return 0;
}
int pthread_cond_init(pthread_cond_t *c, const void *a) {
  (void)c;
  (void)a;
  return 0;
}
int pthread_cond_destroy(pthread_cond_t *c) {
  (void)c;
  return 0;
}
int pthread_cond_signal(pthread_cond_t *c) {
  (void)c;
  return 0;
}
int pthread_cond_broadcast(pthread_cond_t *c) {
  (void)c;
  return 0;
}
int pthread_cond_wait(pthread_cond_t *c, pthread_mutex_t *m) {
  (void)c;
  (void)m;
  return 0;
}
int pthread_cond_timedwait(pthread_cond_t *c, pthread_mutex_t *m,
                           const struct timespec *ts) {
  (void)c;
  (void)m;
  (void)ts;
  return 0;
}
int pthread_condattr_init(pthread_condattr_t *a) {
  (void)a;
  return 0;
}
int pthread_condattr_destroy(pthread_condattr_t *a) {
  (void)a;
  return 0;
}
int pthread_condattr_setclock(pthread_condattr_t *a, int clk) {
  (void)a;
  (void)clk;
  return 0;
}

/* ---- strtod: decimal + hex float + inf/nan; exact pow10 table for
 * |e| <= 22, pow10-by-squaring beyond ---- */

static double pow10i(int e) {
  static const double p10[] = {1e0,  1e1,  1e2,  1e3,  1e4,  1e5,  1e6,  1e7,
                               1e8,  1e9,  1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
                               1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22};
  static const double n10[] = {1e0,   1e-1,  1e-2,  1e-3,  1e-4,  1e-5,
                               1e-6,  1e-7,  1e-8,  1e-9,  1e-10, 1e-11,
                               1e-12, 1e-13, 1e-14, 1e-15, 1e-16, 1e-17,
                               1e-18, 1e-19, 1e-20, 1e-21, 1e-22};
  if (e >= 0 && e <= 22)
    return p10[e];
  if (e < 0 && e >= -22)
    return n10[-e];
  double r = 1.0;
  double b = e < 0 ? 0.1 : 10.0;
  int n = e < 0 ? -e : e;
  while (n) {
    if (n & 1)
      r *= b;
    b *= b;
    n >>= 1;
  }
  return r;
}

static int hexval(char c) {
  if (c >= '0' && c <= '9')
    return c - '0';
  if (c >= 'a' && c <= 'f')
    return c - 'a' + 10;
  if (c >= 'A' && c <= 'F')
    return c - 'A' + 10;
  return -1;
}

double strtod(const char *s, char **end) {
  while (*s == ' ' || *s == '\t' || *s == '\n' || *s == '\r' || *s == '\f' ||
         *s == '\v')
    s++;
  int neg = 0;
  if (*s == '+')
    s++;
  else if (*s == '-') {
    neg = 1;
    s++;
  }
  if ((s[0] == 'i' || s[0] == 'I') && (s[1] == 'n' || s[1] == 'N') &&
      (s[2] == 'f' || s[2] == 'F')) {
    if (end)
      *end = (char *)(s + 3);
    return neg ? -__builtin_huge_val() : __builtin_huge_val();
  }
  if ((s[0] == 'n' || s[0] == 'N') && (s[1] == 'a' || s[1] == 'A') &&
      (s[2] == 'n' || s[2] == 'N')) {
    if (end)
      *end = (char *)(s + 3);
    return neg ? -__builtin_nan("") : __builtin_nan("");
  }
  if (s[0] == '0' && (s[1] == 'x' || s[1] == 'X')) {
    const char *hex = s + 2;
    const char *p = hex;
    double mant = 0.0;
    int any = 0, ndig = 0;
    for (; hexval(*p) >= 0; p++) {
      mant = mant * 16 + hexval(*p);
      any = 1;
      ndig++;
    }
    if (*p == '.') {
      p++;
      for (; hexval(*p) >= 0; p++) {
        mant = mant * 16 + hexval(*p);
        ndig--;
        any = 1;
      }
    }
    if (!any) {
      if (end)
        *end = (char *)s;
      return 0;
    }
    int bexp = ndig * 4;
    if (*p == 'p' || *p == 'P') {
      const char *q = p + 1;
      int esign = 1;
      if (*q == '+')
        q++;
      else if (*q == '-') {
        esign = -1;
        q++;
      }
      if (*q >= '0' && *q <= '9') {
        int v = 0;
        while (*q >= '0' && *q <= '9')
          v = v * 10 + (*q++ - '0');
        bexp += esign * v;
        p = q;
      }
    }
    if (end)
      *end = (char *)p;
    double r = ldexp(mant, bexp);
    return neg ? -r : r;
  }
  double mant = 0.0;
  int any = 0, frac = 0, exp10 = 0;
  while (*s >= '0' && *s <= '9') {
    mant = mant * 10 + (*s - '0');
    any = 1;
    s++;
  }
  if (*s == '.') {
    s++;
    while (*s >= '0' && *s <= '9') {
      mant = mant * 10 + (*s - '0');
      frac--;
      any = 1;
      s++;
    }
  }
  if (!any) {
    if (end)
      *end = (char *)s;
    return 0;
  }
  if (*s == 'e' || *s == 'E') {
    const char *save = s;
    s++;
    int esign = 1;
    if (*s == '+')
      s++;
    else if (*s == '-') {
      esign = -1;
      s++;
    }
    if (*s >= '0' && *s <= '9') {
      while (*s >= '0' && *s <= '9') {
        exp10 = exp10 * 10 + (*s - '0');
        s++;
      }
      exp10 *= esign;
    } else {
      s = save; /* not an exponent */
    }
  }
  if (end)
    *end = (char *)s;
  double r = mant * pow10i(exp10 + frac);
  return neg ? -r : r;
}

} /* extern "C" */
