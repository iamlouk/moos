/* kernel/c-shim/libc.cc — the generic libc surface of the shared C shim
 * (kernel/c-shim/include headers), for ALL C deps running in moosk kernel
 * space (quickjs leg, dropbear/sshd leg). Allocation goes to the moosk buddy
 * allocator (so MOOSK_DEBUG heap tracking sees JS/SSH allocations); time is
 * moosk uptime with a per-dep epoch base (CSHIM_TIME_EPOCH in the per-dep
 * config.h); pthread is a no-op set because the BKL serializes everything.
 *
 * The file is compiled once per dep leg: with -I kernel/c-shim/quickjs (strong
 * symbols, quickjs config) and with -I kernel/c-shim/sshd (weak duplicates,
 * sshd config). On rv64/arm64 both legs are linked and the strong quickjs-leg
 * set wins; on x86_64 (no quickjs leg) the weak sshd-leg set is the only one.
 * The vendored objects are compiled with -I kernel/c-shim/include, so their
 * <time.h> etc. are these shim headers; this file includes them by relative
 * path to get the exact same declarations. */
#include <config.h> /* per-dep: -I kernel/c-shim/quickjs or kernel/c-shim/sshd */

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>

#include "include/assert.h"
#include "include/ctype.h"
#include "include/errno.h"
#include "include/math.h"
#include "include/pthread.h"
#include "include/stdio.h"
#include "include/stdlib.h"
#include "include/string.h"
#include "include/sys/time.h"
#include "include/time.h"
#include "include/unistd.h"

#include "moosk/moosk.hh"
#include "printk.hh"
#include "sched.hh"
#include "time.hh"

/* the moosk buddy allocator (lib/moosk/alloc.cc) exports these with C++
 * linkage (mangled names); the vendored C code needs C symbols, so forward
 * via asm labels (alloc.hh must NOT be included here — its C++-linkage
 * malloc would clash with the extern "C" definitions below) */
void *moosk_cpp_malloc(size_t n) asm("_Z6mallocm");
void moosk_cpp_free(void *p) asm("_Z4freePv");
void *moosk_cpp_calloc(size_t n, size_t m) asm("_Z6callocmm");

extern "C" {

CSHIM_SYM int errno;
CSHIM_SYM char **environ;

CSHIM_SYM void *malloc(size_t n) { return moosk_cpp_malloc(n); }
CSHIM_SYM void free(void *p) { moosk_cpp_free(p); }
CSHIM_SYM void *calloc(size_t n, size_t m) { return moosk_cpp_calloc(n, m); }

CSHIM_SYM void abort(void) { moos::panic("c-shim: abort()"); }
CSHIM_SYM void moos_cshim_assert_fail(const char *expr, const char *file,
                                      int line) {
  moos::panic("c-shim: assert %s (%s:%d)", expr, file, line);
}

/* exit() ends the current moosk task — what a process exit means in the
 * single-session model */
CSHIM_SYM void exit(int code) { moos::sched_task_exit(code); }
CSHIM_SYM void _exit(int code) { moos::sched_task_exit(code); }

CSHIM_SYM int abs(int x) { return x < 0 ? -x : x; }
CSHIM_SYM long labs(long x) { return x < 0 ? -x : x; }

CSHIM_SYM long strtol(const char *s, char **endp, int base) {
  long v = 0;
  int neg = 0;
  if (*s == '-') {
    neg = 1;
    s++;
  }
  for (;;) {
    int d = -1;
    if (*s >= '0' && *s <= '9')
      d = *s - '0';
    else if (*s >= 'a' && *s <= 'z' && base > 10)
      d = *s - 'a' + 10;
    else if (*s >= 'A' && *s <= 'Z' && base > 10)
      d = *s - 'A' + 10;
    if (d < 0 || d >= base)
      break;
    v = v * base + d;
    s++;
  }
  if (endp)
    *endp = (char *)s;
  return neg ? -v : v;
}
CSHIM_SYM unsigned long strtoul(const char *s, char **endp, int base) {
  return (unsigned long)strtol(s, endp, base);
}
CSHIM_SYM long atol(const char *s) { return strtol(s, NULL, 10); }
CSHIM_SYM int atoi(const char *s) { return (int)strtol(s, NULL, 10); }
CSHIM_SYM char *getenv(const char *name) {
  (void)name;
  return NULL;
}
CSHIM_SYM int putenv(char *string) {
  (void)string;
  return 0;
}

CSHIM_SYM void *memchr(const void *p, int c, size_t n) {
  const uint8_t *b = (const uint8_t *)p;
  for (size_t i = 0; i < n; i++)
    if (b[i] == (uint8_t)c)
      return (void *)(b + i);
  return NULL;
}

CSHIM_SYM char *strrchr(const char *s, int c) {
  const char *last = NULL;
  for (;; s++) {
    if (*s == (char)c)
      last = s;
    if (!*s)
      return (char *)last;
  }
}

/* moosk's buddy allocator stores a 16-byte header (order first) below every
 * malloc'd pointer and blocks are 1<<order bytes (lib/moosk/alloc.cc) —
 * that is the usable size realloc needs to copy. */
#define BUDDY_HDR 16
#define BUDDY_ORDER_MAX 40

CSHIM_SYM void *realloc(void *p, size_t n) {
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

CSHIM_SYM char *strcpy(char *dst, const char *src) {
  char *r = dst;
  while ((*dst++ = *src++))
    ;
  return r;
}
CSHIM_SYM char *strncpy(char *dst, const char *src, size_t n) {
  size_t i = 0;
  for (; i < n && src[i]; i++)
    dst[i] = src[i];
  for (; i < n; i++)
    dst[i] = 0;
  return dst;
}
CSHIM_SYM char *strcat(char *dst, const char *src) {
  char *r = dst + strlen(dst);
  while ((*dst++ = *src++))
    ;
  return r;
}
CSHIM_SYM char *strncat(char *dst, const char *src, size_t n) {
  char *r = dst + strlen(dst);
  while (n-- && (*dst++ = *src++))
    ;
  *dst = 0;
  return r;
}
CSHIM_SYM int strcasecmp(const char *a, const char *b) {
  while (*a && tolower((uint8_t)*a) == tolower((uint8_t)*b)) {
    a++;
    b++;
  }
  return tolower((uint8_t)*a) - tolower((uint8_t)*b);
}
CSHIM_SYM int strncasecmp(const char *a, const char *b, size_t n) {
  for (size_t i = 0; i < n; i++) {
    int x = tolower((uint8_t)a[i]), y = tolower((uint8_t)b[i]);
    if (x != y || !a[i])
      return x - y;
  }
  return 0;
}
CSHIM_SYM char *strdup(const char *s) {
  size_t n = strlen(s) + 1;
  char *r = (char *)malloc(n);
  if (r)
    memcpy(r, s, n);
  return r;
}
CSHIM_SYM char *strerror(int errnum) {
  (void)errnum;
  return (char *)"moosk-c-shim";
}
CSHIM_SYM size_t strcspn(const char *s, const char *reject) {
  size_t n = 0;
  while (s[n] && !strchr(reject, s[n]))
    n++;
  return n;
}
CSHIM_SYM size_t strspn(const char *s, const char *accept) {
  size_t n = 0;
  while (s[n] && strchr(accept, s[n]))
    n++;
  return n;
}
CSHIM_SYM char *strtok(char *s, const char *delim) {
  static char *next;
  if (s)
    next = s;
  if (!next || !*next)
    return NULL;
  char *start = next + strspn(next, delim);
  char *end = start + strcspn(start, delim);
  if (*end) {
    *end = 0;
    next = end + 1;
  } else {
    next = end;
  }
  return start;
}

CSHIM_SYM int isdigit(int c) { return c >= '0' && c <= '9'; }
CSHIM_SYM int isalpha(int c) {
  return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z');
}
CSHIM_SYM int isalnum(int c) { return isalpha(c) || isdigit(c); }
CSHIM_SYM int isspace(int c) {
  return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\v' ||
         c == '\f';
}
CSHIM_SYM int isupper(int c) { return c >= 'A' && c <= 'Z'; }
CSHIM_SYM int islower(int c) { return c >= 'a' && c <= 'z'; }
CSHIM_SYM int isprint(int c) { return c >= 32 && c < 127; }
CSHIM_SYM int ispunct(int c) { return isprint(c) && !isalnum(c); }
CSHIM_SYM int iscntrl(int c) { return c < 32 || c == 127; }
CSHIM_SYM int isxdigit(int c) {
  return isdigit(c) || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F');
}
CSHIM_SYM int toupper(int c) { return islower(c) ? c - 'a' + 'A' : c; }
CSHIM_SYM int tolower(int c) { return isupper(c) ? c - 'A' + 'a' : c; }

/* the printf subset the vendored code uses (%s %.*s %c %d %i %u %x %X %p,
 * with 0-pad/width/.* precision and l/ll/z/h length) — moosk's own printf
 * lacks precision, so format here */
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

CSHIM_SYM int vsnprintf(char *buf, size_t cap, const char *fmt, va_list ap) {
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

CSHIM_SYM int snprintf(char *buf, size_t cap, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int n = vsnprintf(buf, cap, fmt, ap);
  va_end(ap);
  return n;
}

CSHIM_SYM int sscanf(const char *str, const char *fmt, ...) {
  (void)str;
  (void)fmt;
  return 0;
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

CSHIM_SYM int printf(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int n = shim_vfprintf(stdout, fmt, ap);
  va_end(ap);
  return n;
}
CSHIM_SYM int fprintf(FILE *f, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int n = shim_vfprintf(f, fmt, ap);
  va_end(ap);
  return n;
}
CSHIM_SYM int vfprintf(FILE *f, const char *fmt, va_list ap) {
  return shim_vfprintf(f, fmt, ap);
}
CSHIM_SYM int putchar(int c) {
  char b = (char)c;
  moos::printk("%v", moosk::strarg{&b, 1});
  return c;
}
CSHIM_SYM int fflush(FILE *f) {
  (void)f;
  return 0;
}
CSHIM_SYM int ferror(FILE *f) {
  (void)f;
  return 0;
}
CSHIM_SYM void perror(const char *s) { moos::printk("c-shim: %s\n", s); }
CSHIM_SYM int fileno(FILE *f) { return f ? f->fd : -1; }

static FILE g_stdin = {0, 0}, g_stdout = {1, 0}, g_stderr = {2, 0};
CSHIM_SYM FILE *stdin = &g_stdin, *stdout = &g_stdout, *stderr = &g_stderr;

/* time: moosk has only the uptime counter; the per-dep CSHIM_TIME_EPOCH is the
 * wall-clock value at boot (UTC only, localtime == gmtime) */
#define SECS_PER_DAY 86400

static time_t now_s(void) {
  return (time_t)CSHIM_TIME_EPOCH + (time_t)(moos::time_uptime_ms() / 1000);
}

CSHIM_SYM struct tm *gmtime_r(const time_t *t, struct tm *tm) {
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

CSHIM_SYM struct tm *localtime_r(const time_t *t, struct tm *tm) {
  return gmtime_r(t, tm); /* no RTC / no timezones in moosk: UTC only */
}

static struct tm tm_static;
static struct tm *tm_of(time_t t) {
  /* civil-from-days (Howard Hinnant's algorithm) */
  long days = (long)t / 86400;
  long secs = (long)t % 86400;
  if (secs < 0) {
    secs += 86400;
    days -= 1;
  }
  tm_static.tm_hour = (int)(secs / 3600);
  tm_static.tm_min = (int)((secs % 3600) / 60);
  tm_static.tm_sec = (int)(secs % 60);
  long z = days + 719468;
  long era = (z >= 0 ? z : z - 146096) / 146097;
  unsigned doe = (unsigned)(z - era * 146097);
  unsigned yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
  long y = (long)yoe + era * 400;
  unsigned doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
  unsigned mp = (5 * doy + 2) / 153;
  tm_static.tm_mday = (int)(doy - (153 * mp + 2) / 5 + 1);
  tm_static.tm_mon = (int)(mp < 10 ? mp + 3 : mp - 9);
  tm_static.tm_year = (int)(y + (tm_static.tm_mon <= 2));
  tm_static.tm_year -= 1900;
  tm_static.tm_wday = (int)((days + 4) % 7);
  if (tm_static.tm_wday < 0)
    tm_static.tm_wday += 7;
  tm_static.tm_yday = (int)doy;
  tm_static.tm_isdst = 0;
  return &tm_static;
}

CSHIM_SYM struct tm *gmtime(const time_t *t) { return tm_of(*t); }
CSHIM_SYM struct tm *localtime(const time_t *t) { return tm_of(*t); }

CSHIM_SYM time_t mktime(struct tm *tm) {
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

CSHIM_SYM time_t time(time_t *t) {
  time_t v = now_s();
  if (t)
    *t = v;
  return v;
}

CSHIM_SYM double difftime(time_t a, time_t b) { return (double)a - (double)b; }

CSHIM_SYM clock_t clock(void) { return (clock_t)moos::time_uptime_ms(); }

CSHIM_SYM int clock_gettime(int clk, struct timespec *ts) {
  (void)clk; /* CLOCK_MONOTONIC and CLOCK_REALTIME are both uptime here */
  uint64_t ms = moos::time_uptime_ms();
  ts->tv_sec = (long)(ms / 1000);
  ts->tv_nsec = (long)(ms % 1000) * 1000000L;
  return 0;
}

CSHIM_SYM int gettimeofday(struct timeval *tv, struct timezone *tz) {
  (void)tz;
  uint64_t ms = moos::time_uptime_ms();
  if (tv) {
    tv->tv_sec = (time_t)CSHIM_TIME_EPOCH + (long)(ms / 1000);
    tv->tv_usec = (long)(ms % 1000) * 1000L;
  }
  return 0;
}

CSHIM_SYM int nanosleep(const struct timespec *req, struct timespec *rem) {
  (void)rem;
  if (req)
    moos::sched_sleep_ms(
        (uint32_t)(req->tv_sec * 1000 + req->tv_nsec / 1000000));
  return 0;
}
CSHIM_SYM unsigned int sleep(unsigned int seconds) {
  moos::sched_sleep_ms(seconds * 1000);
  return 0;
}
CSHIM_SYM int usleep(unsigned int usec) {
  moos::sched_sleep_ms((usec + 999) / 1000);
  return 0;
}

CSHIM_SYM size_t strftime(char *s, size_t max, const char *format,
                          const struct tm *tm) {
  /* minimal: dropbear only uses it for a log timestamp */
  (void)format;
  return (size_t)snprintf(s, max, "%04d-%02d-%02d %02d:%02d:%02d",
                          tm->tm_year + 1900, tm->tm_mon + 1, tm->tm_mday,
                          tm->tm_hour, tm->tm_min, tm->tm_sec);
}

/* pthread: no-op stubs. A JS task runs under the BKL, so there is
 * nothing to actually lock; Atomics.wait degenerates to an immediate
 * "ok" return (documented in moos-quickjs.md) */
CSHIM_SYM int pthread_once(pthread_once_t *once, void (*init)(void)) {
  if (!*once) {
    *once = 1;
    init();
  }
  return 0;
}
CSHIM_SYM int pthread_mutex_init(pthread_mutex_t *m, const void *a) {
  (void)m;
  (void)a;
  return 0;
}
CSHIM_SYM int pthread_mutex_destroy(pthread_mutex_t *m) {
  (void)m;
  return 0;
}
CSHIM_SYM int pthread_mutex_lock(pthread_mutex_t *m) {
  (void)m;
  return 0;
}
CSHIM_SYM int pthread_mutex_unlock(pthread_mutex_t *m) {
  (void)m;
  return 0;
}
CSHIM_SYM int pthread_cond_init(pthread_cond_t *c, const void *a) {
  (void)c;
  (void)a;
  return 0;
}
CSHIM_SYM int pthread_cond_destroy(pthread_cond_t *c) {
  (void)c;
  return 0;
}
CSHIM_SYM int pthread_cond_signal(pthread_cond_t *c) {
  (void)c;
  return 0;
}
CSHIM_SYM int pthread_cond_broadcast(pthread_cond_t *c) {
  (void)c;
  return 0;
}
CSHIM_SYM int pthread_cond_wait(pthread_cond_t *c, pthread_mutex_t *m) {
  (void)c;
  (void)m;
  return 0;
}
CSHIM_SYM int pthread_cond_timedwait(pthread_cond_t *c, pthread_mutex_t *m,
                                     const struct timespec *ts) {
  (void)c;
  (void)m;
  (void)ts;
  return 0;
}
CSHIM_SYM int pthread_condattr_init(pthread_condattr_t *a) {
  (void)a;
  return 0;
}
CSHIM_SYM int pthread_condattr_destroy(pthread_condattr_t *a) {
  (void)a;
  return 0;
}
CSHIM_SYM int pthread_condattr_setclock(pthread_condattr_t *a, int clk) {
  (void)a;
  (void)clk;
  return 0;
}

/* strtod: decimal + hex float + inf/nan; exact pow10 table for
 * |e| <= 22, pow10-by-squaring beyond. Double return needs SSE, which the
 * x86_64 kernel build disables — the sshd leg's simple strtod (posix.cc)
 * covers that case. */
#if !defined(__x86_64__)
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

CSHIM_SYM double strtod(const char *s, char **end) {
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
#endif /* !__x86_64__ */

} /* extern "C" */
