/* kernel/sshd/shim.cc — the libc/POSIX surface the vendored dropbear server
 * (deps/dropbear, compiled against kernel/sshd/shim headers) references,
 * implemented on moosk primitives:
 *  - the session socket is one moos TCP handle (moos_net_* under sched_lock,
 *    waited on via vnet_rx_wait preds, exactly like kernel/net.cc's ops);
 *  - pipes are in-memory rings (the no-fork exec channel uses them);
 *  - a few magic files: the embedded ed25519 host key, /etc/shells,
 *    /dev/urandom (virtio-rng);
 *  - one fixed user "moos" with password "moos" (crypt shim below);
 *  - exit() ends the current moosk task (the session task), which is what
 *    a process exit means in the single-session model.
 * The vendored objects are compiled with -I kernel/sshd/shim so their
 * <stdio.h> etc. are the shim headers; this file includes them by relative
 * path to get the exact same declarations. */
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>

#include "shim/arpa/inet.h"
#include "shim/ctype.h"
#include "shim/dirent.h"
#include "shim/errno.h"
#include "shim/grp.h"
#include "shim/pwd.h"
#include "shim/setjmp.h"
#include "shim/termios.h"
#include "shim/sys/resource.h"
#include "shim/sys/uio.h"
#include "shim/fcntl.h"
#include "shim/netdb.h"
#include "shim/signal.h"
#include "shim/stdio.h"
#include "shim/stdlib.h"
#include "shim/string.h"
#include "shim/sys/select.h"
#include "shim/sys/socket.h"
#include "shim/sys/stat.h"
#include "shim/sys/time.h"
#include "shim/sys/wait.h"
#include "shim/time.h"
#include "shim/unistd.h"

#include "net.hh" /* NET_TCP_* state codes */
#include "netrs.h" /* moos_net_* (cbindgen header of lib/net, in the build dir) */

#include "drivers/virtio/vnet.hh"
#include "drivers/virtio/vrng.hh"
#include "hal.hh"
#include "moosk/moosk.hh"
#include "moosk/printf.hh"
#include "printk.hh"
#include "sched.hh"
#include "time.hh"

/* the moosk buddy allocator exports C++-linkage symbols; the vendored C code
 * needs C symbols, so forward via asm labels (do NOT include alloc.hh here) */
void *moosk_cpp_malloc(size_t n) asm("_Z6mallocm");
void moosk_cpp_free(void *p) asm("_Z4freePv");
void *moosk_cpp_calloc(size_t n, size_t m) asm("_Z6callocmm");

/* the embedded ed25519 host key (openssh private key format), defined in
 * sshd.cc */
extern "C" const unsigned char moos_sshd_hostkey_ed25519[];
extern "C" const unsigned moos_sshd_hostkey_ed25519_len;

namespace moos {
namespace sshd_shim {

#define SHIM_USER "moos"
#define SHIM_PASSWD_CRYPT "$moosk$moos" /* password: "moos" (see crypt()) */
#define SHIM_SHELLS "/bin/sh\n"

#define FD_BASE 8
#define FD_MAX 64
#define PIPE_BUF 4096
#define TCP_RX_BUF 4096
#define SSHD_WAIT_MS 60000 /* per-wait cap so a dead peer ends the session */

enum fd_type { FD_FREE = 0, FD_TCP, FD_PIPE_R, FD_PIPE_W, FD_MEM, FD_URANDOM };

struct pipe_ring {
  uint8_t buf[PIPE_BUF];
  unsigned head, tail; /* [tail, head) is the data */
  int writers;
};

struct shim_fd {
  int type = FD_FREE;
  int handle = -1;                     /* FD_TCP: the moos_net tcp handle */
  pipe_ring *ring = nullptr;           /* FD_PIPE_* */
  const unsigned char *data = nullptr; /* FD_MEM */
  size_t len = 0, pos = 0;             /* FD_MEM */
  uint8_t rxbuf[TCP_RX_BUF]; /* FD_TCP: bytes already recv'd (select() peeks) */
  unsigned rxlen = 0;
  bool closed = false;
};

static shim_fd fds[FD_MAX];

/* sched_lock with the irq discipline (same member-order rule as net.cc's
 * net_lock: the guard is declared AFTER the irq member so it is released
 * while irqs are still off) */
struct irq_restore {
  unsigned long ie;
  ~irq_restore() { hal::hal_irq_restore(ie); }
};
struct net_guard {
  irq_restore irq;
  moosk::guard<moosk::spinlock> g;
  net_guard() : irq{hal::hal_irq_save()}, g(&sched_lock) {}
};

static int fd_alloc(void) {
  for (int i = 0; i < FD_MAX; i++)
    if (fds[i].type == FD_FREE)
      return FD_BASE + i;
  return -1;
}

static shim_fd *fd_of(int fd) {
  int i = fd - FD_BASE;
  if (i < 0 || i >= FD_MAX || fds[i].type == FD_FREE)
    return nullptr;
  return &fds[i];
}

/* ---- TCP socket transport (the session socket) ---- */

struct tcp_wait_ctx {
  shim_fd *f;
  const uint8_t *tx;
  uint32_t txlen;
  int n;
};

/* pred ctx: pump the engine, move pending tx, and fill the peek buffer */
static bool tcp_rx_pred(void *vctx) {
  struct tcp_wait_ctx *c = (struct tcp_wait_ctx *)vctx;
  /* wait pred (sched_lock held, not recursive): pump + flush directly,
   * never sched_wake_* from here */
  moos::net::net_pump_locked();
  if (c->f->rxlen == 0 && !c->f->closed) {
    int n = moos_net_tcp_recv(c->f->handle, c->f->rxbuf, TCP_RX_BUF);
    if (n > 0)
      c->f->rxlen = (unsigned)n;
    else if (n < 0)
      c->f->closed = true;
  }
  if (c->f->rxlen)
    return true;
  int st = moos_net_tcp_state(c->f->handle);
  return c->f->closed || st == NET_TCP_CLOSED || st == NET_TCP_TIMEWAIT ||
         st < 0;
}

/* pred ctx: pump + queue more tx; true when progress or closed */
static bool tcp_tx_pred(void *vctx) {
  struct tcp_wait_ctx *c = (struct tcp_wait_ctx *)vctx;
  moos::net::net_pump_locked();
  if (c->txlen) {
    int n = moos_net_tcp_send(c->f->handle, c->tx, c->txlen);
    if (n > 0) {
      c->tx += n;
      c->txlen -= (uint32_t)n;
      c->n += n;
      return true;
    }
    if (n < 0)
      c->f->closed = true;
  }
  int st = moos_net_tcp_state(c->f->handle);
  return c->f->closed || st == NET_TCP_CLOSED || st < 0;
}

static ssize_t tcp_read(shim_fd *f, void *buf, size_t count) {
  uint8_t *out = (uint8_t *)buf;
  if (f->rxlen) {
    size_t n = f->rxlen < count ? f->rxlen : count;
    memcpy(out, f->rxbuf, n);
    memmove(f->rxbuf, f->rxbuf + n, f->rxlen - n);
    f->rxlen -= (unsigned)n;
    return (ssize_t)n;
  }
  if (f->closed)
    return 0;
  struct tcp_wait_ctx c = {};
  c.f = f;
  bool ok = hal::virtio_net::vnet_rx_wait(tcp_rx_pred, &c, SSHD_WAIT_MS);
  (void)ok;
  if (f->rxlen) {
    size_t n = f->rxlen < count ? f->rxlen : count;
    memcpy(out, f->rxbuf, n);
    memmove(f->rxbuf, f->rxbuf + n, f->rxlen - n);
    f->rxlen -= (unsigned)n;
    return (ssize_t)n;
  }
  return f->closed ? 0 : -1; /* timeout with nothing: report EOF-ish error */
}

static ssize_t tcp_write(shim_fd *f, const void *buf, size_t count) {
  struct tcp_wait_ctx c = {};
  c.f = f;
  c.tx = (const uint8_t *)buf;
  c.txlen = (uint32_t)count;
  while (c.txlen && !f->closed) {
    {
      net_guard ng;
      int n = moos_net_tcp_send(f->handle, c.tx, c.txlen);
      moos_net_poll();
      if (n > 0) {
        c.tx += n;
        c.txlen -= (uint32_t)n;
        c.n += n;
      } else if (n < 0) {
        f->closed = true;
      }
    }
    if (c.txlen && !f->closed) {
      /* wait for tx space / peer activity */
      struct tcp_wait_ctx w = {};
      w.f = f;
      w.tx = c.tx;
      w.txlen = c.txlen;
      hal::virtio_net::vnet_rx_wait(tcp_tx_pred, &w, SSHD_WAIT_MS);
      c.tx = w.tx;
      c.txlen = w.txlen;
      c.n += w.n;
    }
  }
  if (f->closed && !c.n) {
    errno = EPIPE;
    return -1;
  }
  return c.n;
}

/* ---- pipes ---- */

static int pipe_alloc(int *fd_r, int *fd_w) {
  int r = fd_alloc();
  if (r < 0)
    return -1;
  /* mark r's slot BEFORE allocating w, else fd_alloc hands out r twice */
  fds[r - FD_BASE].type = FD_PIPE_R;
  int w = fd_alloc();
  if (w < 0) {
    fds[r - FD_BASE].type = FD_FREE;
    return -1;
  }
  static pipe_ring rings[8];
  static int ring_next;
  if (ring_next >= 8) {
    fds[r - FD_BASE].type = FD_FREE;
    fds[w - FD_BASE].type = FD_FREE;
    return -1;
  }
  pipe_ring *ring = &rings[ring_next++];
  ring->head = ring->tail = 0;
  ring->writers = 1;
  fds[r - FD_BASE].ring = ring;
  fds[w - FD_BASE].type = FD_PIPE_W;
  fds[w - FD_BASE].ring = ring;
  *fd_r = r;
  *fd_w = w;
  return 0;
}

static unsigned pipe_avail(const pipe_ring *r) {
  return (r->head + PIPE_BUF - r->tail) % PIPE_BUF;
}

static ssize_t pipe_read(shim_fd *f, void *buf, size_t count) {
  pipe_ring *r = f->ring;
  unsigned avail = pipe_avail(r);
  if (!avail)
    return 0; /* EOF when the last writer is gone, nothing yet otherwise */
  if (avail > count)
    avail = (unsigned)count;
  for (unsigned i = 0; i < avail; i++)
    ((uint8_t *)buf)[i] = r->buf[(r->tail + i) % PIPE_BUF];
  r->tail = (r->tail + avail) % PIPE_BUF;
  return (ssize_t)avail;
}

static ssize_t pipe_write(shim_fd *f, const void *buf, size_t count) {
  pipe_ring *r = f->ring;
  unsigned space = PIPE_BUF - 1 - pipe_avail(r);
  /* single-session model: a full ring drops bytes (the fixed command never
   * reads its stdin) rather than blocking the session task */
  unsigned n = space < count ? space : (unsigned)count;
  for (unsigned i = 0; i < n; i++)
    r->buf[(r->head + i) % PIPE_BUF] = ((const uint8_t *)buf)[i];
  r->head = (r->head + n) % PIPE_BUF;
  return (ssize_t)count;
}

/* ---- select: is any watched fd ready? ---- */

struct select_ctx {
  fd_set *r, *w;
  int nfds;
  bool any;
};

static bool fd_readable(shim_fd *f) {
  switch (f->type) {
  case FD_TCP:
    return f->rxlen > 0 || f->closed;
  case FD_PIPE_R:
    return f->ring->head != f->ring->tail || f->ring->writers == 0;
  case FD_MEM:
    return f->pos < f->len;
  case FD_URANDOM:
    return true;
  default:
    return false;
  }
}

static bool select_pred(void *vctx) {
  struct select_ctx *c = (struct select_ctx *)vctx;
  /* pump the engine so TCP progress is visible */
  moos::net::net_pump_locked();
  c->any = false;
  for (int fd = 0; fd < c->nfds && fd < FD_BASE + FD_MAX; fd++) {
    if (c->r && FD_ISSET(fd, c->r)) {
      shim_fd *f = fd_of(fd);
      if (f && f->type == FD_TCP && f->rxlen == 0 && !f->closed) {
        int n = moos_net_tcp_recv(f->handle, f->rxbuf, TCP_RX_BUF);
        if (n > 0)
          f->rxlen = (unsigned)n;
        else if (n < 0)
          f->closed = true;
      }
      if (f && fd_readable(f))
        c->any = true;
    }
    if (c->w && FD_ISSET(fd, c->w)) {
      shim_fd *f = fd_of(fd);
      if (f && (f->type == FD_TCP || f->type == FD_PIPE_W))
        c->any = true; /* tcp tx space is checked by write(); pipes never
                           block in this model */
    }
  }
  return c->any;
}

/* ---- time ---- */

#define SHIM_EPOCH 1767225600 /* 2026-01-01T00:00:00Z; moosk has no RTC */

static time_t now_s(void) {
  return (time_t)SHIM_EPOCH + (time_t)(time_uptime_ms() / 1000);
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

} /* namespace sshd_shim */
} /* namespace moos */

/* the quickjs libc shim (kernel/quickjs/libc-shim.cc) provides the generic
 * libc bits too; these duplicates are weak so the link picks one definition */
#define SHIM_WEAK __attribute__((weak))
using namespace moos::sshd_shim;

extern "C" {

SHIM_WEAK int errno;
char **environ;

/* ---- allocator ---- */
SHIM_WEAK void *malloc(size_t n) { return moosk_cpp_malloc(n); }
SHIM_WEAK void *calloc(size_t n, size_t m) { return moosk_cpp_calloc(n, m); }
SHIM_WEAK void *realloc(void *p, size_t n) {
  /* buddy allocator: 16-byte header holds the block order below the pointer */
  if (!p)
    return malloc(n);
  if (!n) {
    free(p);
    return NULL;
  }
  uint32_t order = *(const uint32_t *)((const uint8_t *)p - 16);
  size_t old = (size_t)1 << order;
  void *q = malloc(n);
  if (!q)
    return NULL;
  memcpy(q, p, old < n ? old : n);
  free(p);
  return q;
}
SHIM_WEAK void free(void *p) { moosk_cpp_free(p); }

SHIM_WEAK void abort(void) { moos::panic("sshd shim: abort()"); }
void exit(int code) { moos::sched_task_exit(code); }
void _exit(int code) { moos::sched_task_exit(code); }

SHIM_WEAK int abs(int x) { return x < 0 ? -x : x; }
SHIM_WEAK long labs(long x) { return x < 0 ? -x : x; }

long strtol(const char *s, char **endp, int base) {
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
unsigned long strtoul(const char *s, char **endp, int base) {
  return (unsigned long)strtol(s, endp, base);
}
long atol(const char *s) { return strtol(s, NULL, 10); }
int atoi(const char *s) { return (int)strtol(s, NULL, 10); }
#if !defined(__x86_64__) /* double return needs SSE, disabled on x86_64;       \
                            unused by the server files */
SHIM_WEAK double strtod(const char *s, char **endp) {
  double v = 0;
  while (*s >= '0' && *s <= '9') {
    v = v * 10 + (*s - '0');
    s++;
  }
  if (endp)
    *endp = (char *)s;
  return v;
}
#endif
char *getenv(const char *name) {
  (void)name;
  return NULL;
}
int putenv(char *string) {
  (void)string;
  return 0;
}

/* ---- string / mem ---- */
SHIM_WEAK void *memchr(const void *p, int c, size_t n) {
  const uint8_t *b = (const uint8_t *)p;
  for (size_t i = 0; i < n; i++)
    if (b[i] == (uint8_t)c)
      return (void *)(b + i);
  return NULL;
}
char *strcpy(char *dst, const char *src) {
  char *r = dst;
  while ((*dst++ = *src++))
    ;
  return r;
}
char *strncpy(char *dst, const char *src, size_t n) {
  size_t i = 0;
  for (; i < n && src[i]; i++)
    dst[i] = src[i];
  for (; i < n; i++)
    dst[i] = 0;
  return dst;
}
char *strcat(char *dst, const char *src) {
  char *r = dst + strlen(dst);
  while ((*dst++ = *src++))
    ;
  return r;
}
char *strncat(char *dst, const char *src, size_t n) {
  char *r = dst + strlen(dst);
  while (n-- && (*dst++ = *src++))
    ;
  *dst = 0;
  return r;
}
int strcasecmp(const char *a, const char *b) {
  while (*a && tolower((uint8_t)*a) == tolower((uint8_t)*b)) {
    a++;
    b++;
  }
  return tolower((uint8_t)*a) - tolower((uint8_t)*b);
}
int strncasecmp(const char *a, const char *b, size_t n) {
  for (size_t i = 0; i < n; i++) {
    int x = tolower((uint8_t)a[i]), y = tolower((uint8_t)b[i]);
    if (x != y || !a[i])
      return x - y;
  }
  return 0;
}
SHIM_WEAK char *strrchr(const char *s, int c) {
  const char *last = NULL;
  for (;; s++) {
    if (*s == (char)c)
      last = s;
    if (!*s)
      return (char *)last;
  }
}
char *strdup(const char *s) {
  size_t n = strlen(s) + 1;
  char *r = (char *)malloc(n);
  if (r)
    memcpy(r, s, n);
  return r;
}
char *strerror(int errnum) {
  (void)errnum;
  return (char *)"moosk-shim";
}
size_t strcspn(const char *s, const char *reject) {
  size_t n = 0;
  while (s[n] && !strchr(reject, s[n]))
    n++;
  return n;
}
size_t strspn(const char *s, const char *accept) {
  size_t n = 0;
  while (s[n] && strchr(accept, s[n]))
    n++;
  return n;
}
char *strtok(char *s, const char *delim) {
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

/* ---- ctype ---- */
int isdigit(int c) { return c >= '0' && c <= '9'; }
int isalpha(int c) { return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z'); }
int isalnum(int c) { return isalpha(c) || isdigit(c); }
int isspace(int c) {
  return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\v' ||
         c == '\f';
}
int isupper(int c) { return c >= 'A' && c <= 'Z'; }
int islower(int c) { return c >= 'a' && c <= 'z'; }
int isprint(int c) { return c >= 32 && c < 127; }
int isxdigit(int c) {
  return isdigit(c) || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F');
}
int toupper(int c) { return islower(c) ? c - 'a' + 'A' : c; }
int tolower(int c) { return isupper(c) ? c - 'A' + 'a' : c; }

/* ---- stdio ---- */
static FILE shim_stdin = {0, 0}, shim_stdout = {1, 0}, shim_stderr = {2, 0};
SHIM_WEAK FILE *stdin = &shim_stdin, *stdout = &shim_stdout,
               *stderr = &shim_stderr;

SHIM_WEAK int snprintf(char *str, size_t size, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int r = moosk_vsnprintf(str, size, fmt, ap);
  va_end(ap);
  return r;
}
SHIM_WEAK int vsnprintf(char *str, size_t size, const char *fmt, va_list ap) {
  return moosk_vsnprintf(str, size, fmt, ap);
}
int sscanf(const char *str, const char *fmt, ...) {
  (void)str;
  (void)fmt;
  return 0;
}
static void emit_printk(void *arg, char c) {
  (void)arg;
  char b[2] = {c, 0};
  moos::printk("%s", b);
}
SHIM_WEAK int printf(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  moosk_vprintf(emit_printk, nullptr, fmt, ap);
  va_end(ap);
  return 0;
}
SHIM_WEAK int vfprintf(FILE *f, const char *fmt, va_list ap) {
  (void)f;
  return moosk_vsnprintf(nullptr, 0, fmt, ap) >= 0 ? 0 : -1;
}
SHIM_WEAK int fprintf(FILE *f, const char *fmt, ...) {
  (void)f;
  va_list ap;
  va_start(ap, fmt);
  char buf[512];
  int r = moosk_vsnprintf(buf, sizeof(buf), fmt, ap);
  va_end(ap);
  moos::printk("%s", buf);
  return r;
}
SHIM_WEAK int putchar(int c) {
  char b[2] = {(char)c, 0};
  moos::printk("%s", b);
  return c;
}
SHIM_WEAK int fflush(FILE *f) {
  (void)f;
  return 0;
}
int ferror(FILE *f) {
  (void)f;
  return 0;
}
void perror(const char *s) { moos::printk("sshd: %s\n", s); }

FILE *fopen(const char *path, const char *mode) {
  int flags = O_RDONLY;
  if (mode[0] == 'w')
    flags = O_WRONLY | O_CREAT | O_TRUNC;
  else if (mode[0] == 'a')
    flags = O_WRONLY | O_CREAT | O_APPEND;
  int fd = open(path, flags);
  if (fd < 0)
    return NULL;
  FILE *f = (FILE *)calloc(1, sizeof(FILE));
  if (!f) {
    close(fd);
    return NULL;
  }
  f->fd = fd;
  f->own = 1;
  return f;
}
FILE *fdopen(int fd, const char *mode) {
  (void)mode;
  FILE *f = (FILE *)calloc(1, sizeof(FILE));
  if (!f)
    return NULL;
  f->fd = fd;
  f->own = 0;
  return f;
}
int fclose(FILE *f) {
  if (!f)
    return -1;
  int r = f->own ? close(f->fd) : 0;
  free(f);
  return r;
}
size_t fread(void *ptr, size_t size, size_t nmemb, FILE *f) {
  size_t want = size * nmemb;
  size_t got = 0;
  while (got < want) {
    ssize_t n = read(f->fd, (char *)ptr + got, want - got);
    if (n <= 0)
      break;
    got += (size_t)n;
  }
  return size ? got / size : 0;
}
size_t fwrite(const void *ptr, size_t size, size_t nmemb, FILE *f) {
  size_t want = size * nmemb;
  ssize_t n = write(f->fd, ptr, want);
  return n <= 0 ? 0 : (size_t)n / size;
}
int fgetc(FILE *f) {
  char c;
  return read(f->fd, &c, 1) == 1 ? (int)(uint8_t)c : -1;
}
int fputc(int c, FILE *f) { return write(f->fd, &c, 1) == 1 ? c : -1; }
char *fgets(char *s, int size, FILE *f) {
  int i = 0;
  while (i < size - 1) {
    char c;
    if (read(f->fd, &c, 1) != 1)
      break;
    s[i++] = c;
    if (c == '\n')
      break;
  }
  s[i] = 0;
  return i ? s : NULL;
}

/* ---- fds: open/read/write/close/pipe/select ---- */

int open(const char *path, int flags, ...) {
  const char *hk = "dropbear_ed25519_host_key";
  size_t plen = strlen(path), hkl = strlen(hk);
  if (plen >= hkl && !strcmp(path + plen - hkl, hk)) {
    int fd = fd_alloc();
    if (fd < 0) {
      errno = ENOMEM;
      return -1;
    }
    shim_fd *f = fd_of(fd);
    f->type = FD_MEM;
    f->data = moos_sshd_hostkey_ed25519;
    f->len = moos_sshd_hostkey_ed25519_len;
    f->pos = 0;
    return fd;
  }
  if (!strcmp(path, "/etc/shells")) {
    int fd = fd_alloc();
    if (fd < 0) {
      errno = ENOMEM;
      return -1;
    }
    shim_fd *f = fd_of(fd);
    f->type = FD_MEM;
    f->data = (const unsigned char *)SHIM_SHELLS;
    f->len = strlen(SHIM_SHELLS);
    f->pos = 0;
    return fd;
  }
  if (!strcmp(path, "/dev/urandom") || !strcmp(path, "/dev/random")) {
    int fd = fd_alloc();
    if (fd < 0) {
      errno = ENOMEM;
      return -1;
    }
    fds[fd - FD_BASE].type = (flags & O_WRONLY) ? FD_URANDOM : FD_URANDOM;
    return fd;
  }
  errno = ENOENT;
  return -1;
}

ssize_t read(int fd, void *buf, size_t count) {
  shim_fd *f = fd_of(fd);
  if (!f) {
    errno = EBADF;
    return -1;
  }
  switch (f->type) {
  case FD_TCP:
    return tcp_read(f, buf, count);
  case FD_PIPE_R:
    return pipe_read(f, buf, count);
  case FD_MEM: {
    size_t avail = f->len - f->pos;
    size_t n = avail < count ? avail : count;
    memcpy(buf, f->data + f->pos, n);
    f->pos += n;
    return (ssize_t)n;
  }
  case FD_URANDOM:
    if (moos::hal::virtio_rng::vrng_available())
      moos::hal::virtio_rng::vrng_read((uint8_t *)buf, (uint32_t)count);
    else
      for (size_t i = 0; i < count; i++)
        ((uint8_t *)buf)[i] = (uint8_t)(moos::time_uptime_ms() >> (i % 8));
    return (ssize_t)count;
  default:
    errno = EBADF;
    return -1;
  }
}

ssize_t write(int fd, const void *buf, size_t count) {
  shim_fd *f = fd_of(fd);
  if (!f) {
    errno = EBADF;
    return -1;
  }
  switch (f->type) {
  case FD_TCP:
    return tcp_write(f, buf, count);
  case FD_PIPE_W:
    return pipe_write(f, buf, count);
  case FD_URANDOM: /* write_urandom() in dbrandom.c: discard */
    return (ssize_t)count;
  default:
    errno = EBADF;
    return -1;
  }
}

int close(int fd) {
  shim_fd *f = fd_of(fd);
  if (!f) {
    errno = EBADF;
    return -1;
  }
  if (f->type == FD_TCP) {
    {
      net_guard ng;
      moos_net_tcp_close(f->handle);
      moos_net_poll();
    }
    f->closed = true;
  } else if (f->type == FD_PIPE_W && f->ring && f->ring->writers > 0) {
    f->ring->writers--;
  }
  f->type = FD_FREE;
  return 0;
}

int pipe(int fds2[2]) {
  if (pipe_alloc(&fds2[0], &fds2[1]) != 0) {
    errno = ENOMEM;
    return -1;
  }
  return 0;
}

int fcntl(int fd, int cmd, ...) {
  (void)fd;
  (void)cmd;
  return 0;
}
off_t lseek(int fd, off_t offset, int whence) {
  (void)fd;
  (void)offset;
  (void)whence;
  return 0;
}
int dup2(int oldfd, int newfd) {
  (void)oldfd;
  return newfd;
}
int ftruncate(int fd, off_t length) {
  (void)fd;
  (void)length;
  return 0;
}

int select(int nfds, fd_set *readfds, fd_set *writefds, fd_set *exceptfds,
           struct timeval *timeout) {
  (void)exceptfds;
  struct select_ctx c = {};
  c.r = readfds;
  c.w = writefds;
  c.nfds = nfds;
  uint64_t deadline = timeout ? moos::time_uptime_ms() +
                                    (uint64_t)timeout->tv_sec * 1000 +
                                    (uint64_t)timeout->tv_usec / 1000
                              : 0;
  for (;;) {
    /* check readiness without pumping first (fast path) */
    c.any = false;
    for (int fd = 0; fd < nfds && fd < FD_BASE + FD_MAX; fd++) {
      if (c.r && FD_ISSET(fd, c.r)) {
        shim_fd *f = fd_of(fd);
        if (f && fd_readable(f))
          c.any = true;
      }
      if (c.w && FD_ISSET(fd, c.w)) {
        shim_fd *f = fd_of(fd);
        if (f && (f->type == FD_TCP || f->type == FD_PIPE_W))
          c.any = true;
      }
    }
    if (c.any)
      break;
    uint32_t wait_ms;
    if (!timeout)
      wait_ms = SSHD_WAIT_MS;
    else {
      uint64_t now = moos::time_uptime_ms();
      if (now >= deadline) {
        return 0; /* timeout */
      }
      uint64_t rem = deadline - now;
      wait_ms = rem > SSHD_WAIT_MS ? SSHD_WAIT_MS : (uint32_t)rem;
      if (!wait_ms)
        wait_ms = 1;
    }
    /* pump + re-check under the rx waitq */
    struct select_ctx pc = c;
    bool ok = moos::hal::virtio_net::vnet_rx_wait(select_pred, &pc, wait_ms);
    c.any = pc.any;
    if (ok && c.any)
      break;
    if (timeout && moos::time_uptime_ms() >= deadline)
      return 0;
    if (!timeout && !c.any)
      return 0; /* bounded wait expired */
  }
  /* fill the result sets with what is actually ready now */
  int n = 0;
  if (c.r)
    for (int fd = 0; fd < nfds && fd < FD_BASE + FD_MAX; fd++)
      if (FD_ISSET(fd, c.r)) {
        shim_fd *f = fd_of(fd);
        bool rdy = f && fd_readable(f);
        if (!rdy)
          FD_CLR(fd, c.r);
        else
          n++;
      }
  if (c.w)
    for (int fd = 0; fd < nfds && fd < FD_BASE + FD_MAX; fd++)
      if (FD_ISSET(fd, c.w)) {
        shim_fd *f = fd_of(fd);
        bool rdy = f && (f->type == FD_TCP || f->type == FD_PIPE_W);
        if (!rdy)
          FD_CLR(fd, c.w);
        else
          n++;
      }
  return n;
}

/* ---- socket API stubs (only address queries are real) ---- */

int socket(int domain, int type, int protocol) {
  (void)domain;
  (void)type;
  (void)protocol;
  errno = ENOSYS;
  return -1;
}
int bind(int fd, const struct sockaddr *addr, socklen_t len) {
  (void)fd;
  (void)addr;
  (void)len;
  errno = ENOSYS;
  return -1;
}
int listen(int fd, int backlog) {
  (void)fd;
  (void)backlog;
  errno = ENOSYS;
  return -1;
}
int accept(int fd, struct sockaddr *addr, socklen_t *len) {
  (void)fd;
  (void)addr;
  (void)len;
  errno = ENOSYS;
  return -1;
}
int connect(int fd, const struct sockaddr *addr, socklen_t len) {
  (void)fd;
  (void)addr;
  (void)len;
  errno = ENOSYS;
  return -1;
}
int setsockopt(int fd, int level, int optname, const void *optval,
               socklen_t len) {
  (void)fd;
  (void)level;
  (void)optname;
  (void)optval;
  (void)len;
  return 0;
}
int getsockopt(int fd, int level, int optname, void *optval, socklen_t *len) {
  (void)fd;
  (void)level;
  (void)optname;
  if (optval && len && *len >= (socklen_t)sizeof(int))
    *(int *)optval = 0;
  return 0;
}
static void fill_addr(struct sockaddr *addr, socklen_t *len, uint32_t ip,
                      uint16_t port) {
  struct sockaddr_in *in = (struct sockaddr_in *)addr;
  memset(in, 0, sizeof(*in));
  in->sin_family = AF_INET;
  in->sin_port = htons(port);
  in->sin_addr.s_addr = htonl(ip);
  if (len)
    *len = sizeof(*in);
}
int getsockname(int fd, struct sockaddr *addr, socklen_t *len) {
  if (!fd_of(fd))
    return -1;
  fill_addr(addr, len, 0x0a00020f, 2222); /* 10.0.2.15:2222 */
  return 0;
}
int getpeername(int fd, struct sockaddr *addr, socklen_t *len) {
  if (!fd_of(fd))
    return -1;
  fill_addr(addr, len, 0x0a000202, 22); /* 10.0.2.2:22 */
  return 0;
}
ssize_t send(int fd, const void *buf, size_t len, int flags) {
  (void)flags;
  return write(fd, buf, len);
}
ssize_t recv(int fd, void *buf, size_t len, int flags) {
  (void)flags;
  return read(fd, buf, len);
}
int shutdown(int fd, int how) {
  (void)fd;
  (void)how;
  return 0;
}
uint16_t htons(uint16_t v) { return (uint16_t)((v >> 8) | (v << 8)); }
uint16_t ntohs(uint16_t v) { return htons(v); }
uint32_t htonl(uint32_t v) {
  return ((v & 0xff) << 24) | ((v & 0xff00) << 8) | ((v >> 8) & 0xff00) |
         (v >> 24);
}
uint32_t ntohl(uint32_t v) { return htonl(v); }
const char *inet_ntoa(struct in_addr a) {
  static char buf[16];
  uint32_t h = ntohl(a.s_addr);
  snprintf(buf, sizeof(buf), "%u.%u.%u.%u", (h >> 24) & 0xff, (h >> 16) & 0xff,
           (h >> 8) & 0xff, h & 0xff);
  return buf;
}
int inet_pton(int af, const char *src, void *dst) {
  (void)af;
  (void)src;
  (void)dst;
  return 0;
}
int inet_aton(const char *src, struct in_addr *dst) {
  (void)src;
  (void)dst;
  return 0;
}
struct hostent *gethostbyaddr(const void *addr, socklen_t len, int type) {
  (void)addr;
  (void)len;
  (void)type;
  return NULL;
}
int getaddrinfo(const char *node, const char *service,
                const struct addrinfo *hints, struct addrinfo **res) {
  (void)node;
  (void)service;
  (void)hints;
  (void)res;
  return EAI_NONAME;
}
void freeaddrinfo(struct addrinfo *res) { (void)res; }
int getnameinfo(const struct sockaddr *sa, socklen_t salen, char *host,
                socklen_t hostlen, char *serv, socklen_t servlen, int flags) {
  (void)salen;
  (void)flags;
  const struct sockaddr_in *in = (const struct sockaddr_in *)sa;
  if (host && hostlen)
    snprintf(host, hostlen, "%s", inet_ntoa(in->sin_addr));
  if (serv && servlen)
    snprintf(serv, servlen, "%u", ntohs(in->sin_port));
  return 0;
}
struct hostent *gethostbyname(const char *name) {
  (void)name;
  return NULL;
}
struct servent *getservbyname(const char *name, const char *proto) {
  (void)name;
  (void)proto;
  return NULL;
}

/* ---- process/identity stubs ---- */
pid_t getpid(void) { return 1; }
pid_t getppid(void) { return 0; }
uid_t getuid(void) { return 0; }
uid_t geteuid(void) { return 0; }
gid_t getgid(void) { return 0; }
gid_t getegid(void) { return 0; }
pid_t fork(void) {
  errno = ENOSYS; /* patched out of svr-chansession.c; never called */
  return -1;
}
pid_t vfork(void) { return fork(); }
int execvp(const char *file, char *const argv[]) {
  (void)file;
  (void)argv;
  errno = ENOSYS;
  return -1;
}
int execv(const char *path, char *const argv[]) {
  (void)path;
  (void)argv;
  errno = ENOSYS;
  return -1;
}
int execve(const char *path, char *const argv[], char *const envp[]) {
  (void)path;
  (void)argv;
  (void)envp;
  errno = ENOSYS;
  return -1;
}
int fileno(FILE *f) { return f ? f->fd : -1; }
int setsid(void) { return 1; }
int chdir(const char *path) {
  (void)path;
  return 0;
}
char *getcwd(char *buf, size_t size) {
  if (size < 2)
    return NULL;
  strcpy(buf, "/");
  return buf;
}
int gethostname(char *name, size_t len) {
  if (len < 5)
    return -1;
  strcpy(name, "moosk");
  return 0;
}
int kill(pid_t pid, int sig) {
  (void)pid;
  (void)sig;
  return 0;
}
int getgroups(int size, gid_t list[]) {
  (void)size;
  (void)list;
  /* moosk is a non-multiuser kernel: no supplementary groups exist */
  errno = ENOSYS;
  return -1;
}
int link(const char *oldpath, const char *newpath) {
  (void)oldpath;
  (void)newpath;
  errno = ENOSYS;
  return -1;
}
int unlink(const char *path) {
  (void)path;
  errno = ENOSYS;
  return -1;
}
int chown(const char *path, uid_t owner, gid_t group) {
  (void)path;
  (void)owner;
  (void)group;
  return 0;
}
int chmod(const char *path, mode_t mode) {
  (void)path;
  (void)mode;
  return 0;
}
int setuid(uid_t uid) {
  (void)uid;
  return 0;
}
int setgid(gid_t gid) {
  (void)gid;
  return 0;
}
int initgroups(const char *user, gid_t group) {
  (void)user;
  (void)group;
  return 0;
}
int fsync(int fd) {
  (void)fd;
  return 0;
}
int fdatasync(int fd) {
  (void)fd;
  return 0;
}
pid_t waitpid(pid_t pid, int *status, int options) {
  (void)pid;
  (void)status;
  (void)options;
  errno = 10; /* ECHILD */
  return -1;
}
pid_t wait(int *status) { return waitpid(-1, status, 0); }
unsigned int sleep(unsigned int seconds) {
  moos::sched_sleep_ms(seconds * 1000);
  return 0;
}
int usleep(unsigned int usec) {
  moos::sched_sleep_ms((usec + 999) / 1000);
  return 0;
}

/* ---- signal: no-ops (single session, BKL) ---- */
sighandler_t signal(int signum, sighandler_t handler) {
  (void)signum;
  (void)handler;
  return SIG_DFL;
}
int sigaction(int signum, const struct sigaction *act,
              struct sigaction *oldact) {
  (void)signum;
  (void)act;
  if (oldact)
    memset(oldact, 0, sizeof(*oldact));
  return 0;
}
int sigemptyset(sigset_t *set) {
  *set = 0;
  return 0;
}

/* ---- pwd/grp: one fixed user ---- */
static char pw_name[] = SHIM_USER;
static char pw_passwd[] = SHIM_PASSWD_CRYPT;
static char pw_dir[] = "/";
static char pw_shell[] = "/bin/sh";
static struct passwd the_pw = {pw_name, pw_passwd, 0,       0,
                               pw_name, pw_dir,    pw_shell};
struct passwd *getpwnam(const char *name) {
  return !strcmp(name, SHIM_USER) ? &the_pw : NULL;
}
struct passwd *getpwuid(uid_t uid) { return uid == 0 ? &the_pw : NULL; }
struct group *getgrnam(const char *name) {
  (void)name;
  return NULL;
}
int setgroups(size_t size, const gid_t *list) {
  (void)size;
  (void)list;
  return 0;
}

/* crypt: "$moosk$<password>" pseudo-hash — test-only, see localoptions docs */
char *crypt(const char *key, const char *salt) {
  static char out[64];
  if (strncmp(salt, "$moosk$", 7) != 0)
    return NULL;
  if (!strcmp(key, salt + 7)) {
    strncpy(out, salt, sizeof(out) - 1);
    out[sizeof(out) - 1] = 0;
  } else {
    strcpy(out, "$moosk$?");
  }
  return out;
}

/* ---- misc ---- */
int stat(const char *path, struct stat *st) {
  (void)path;
  memset(st, 0, sizeof(*st));
  st->st_mode = S_IFREG;
  return 0;
}
int fstat(int fd, struct stat *st) {
  (void)fd;
  memset(st, 0, sizeof(*st));
  st->st_mode = S_IFREG;
  return 0;
}
int ioctl(int fd, unsigned long request, ...) {
  (void)fd;
  (void)request;
  errno = ENOSYS;
  return -1;
}
int getrlimit(int resource, struct rlimit *rlim) {
  (void)resource;
  rlim->rlim_cur = rlim->rlim_max = ~0UL;
  return 0;
}
int setrlimit(int resource, const struct rlimit *rlim) {
  (void)resource;
  (void)rlim;
  return 0;
}
int tcgetattr(int fd, struct termios *t) {
  (void)fd;
  memset(t, 0, sizeof(*t));
  return 0;
}
int tcsetattr(int fd, int action, const struct termios *t) {
  (void)fd;
  (void)action;
  (void)t;
  return 0;
}
DIR *opendir(const char *name) {
  (void)name;
  return NULL;
}
struct dirent *readdir(DIR *dirp) {
  (void)dirp;
  return NULL;
}
int closedir(DIR *dirp) {
  (void)dirp;
  return 0;
}
int setjmp(jmp_buf env) {
  (void)env;
  return 0;
}
void longjmp(jmp_buf env, int val) {
  (void)env;
  moos::panic("sshd shim: longjmp(%d)", val);
}
void shim_assert_fail(const char *expr, const char *file, int line) {
  moos::panic("sshd shim: assert %s (%s:%d)", expr, file, line);
}
ssize_t getrandom(void *buf, size_t buflen, unsigned int flags) {
  (void)flags;
  if (moos::hal::virtio_rng::vrng_available())
    moos::hal::virtio_rng::vrng_read((uint8_t *)buf, (uint32_t)buflen);
  else {
    /* no virtio-rng: deterministic-ish fallback (uptime + address mix) */
    uint64_t seed = moos::time_uptime_ms() ^ (uint64_t)(uintptr_t)buf;
    for (size_t i = 0; i < buflen; i++) {
      seed = seed * 6364136223846793005ULL + 1442695040888963407ULL;
      ((uint8_t *)buf)[i] = (uint8_t)(seed >> 33);
    }
  }
  return (ssize_t)buflen;
}
ssize_t readv(int fd, const struct iovec *iov, int iovcnt) {
  ssize_t total = 0;
  for (int i = 0; i < iovcnt; i++) {
    ssize_t n = read(fd, iov[i].iov_base, iov[i].iov_len);
    if (n < 0)
      return total ? total : n;
    total += n;
    if ((size_t)n < iov[i].iov_len)
      break;
  }
  return total;
}
ssize_t writev(int fd, const struct iovec *iov, int iovcnt) {
  ssize_t total = 0;
  for (int i = 0; i < iovcnt; i++) {
    ssize_t n = write(fd, iov[i].iov_base, iov[i].iov_len);
    if (n < 0)
      return total ? total : n;
    total += n;
  }
  return total;
}

/* ---- time ---- */
SHIM_WEAK int gettimeofday(struct timeval *tv, struct timezone *tz) {
  (void)tz;
  if (tv) {
    uint64_t ms = moos::time_uptime_ms();
    tv->tv_sec = (time_t)SHIM_EPOCH + (time_t)(ms / 1000);
    tv->tv_usec = (long)((ms % 1000) * 1000);
  }
  return 0;
}
SHIM_WEAK time_t time(time_t *t) {
  time_t n = now_s();
  if (t)
    *t = n;
  return n;
}
struct tm *gmtime(const time_t *t) { return tm_of(*t); }
struct tm *localtime(const time_t *t) { return tm_of(*t); }
clock_t clock(void) { return (clock_t)moos::time_uptime_ms(); }
int nanosleep(const struct timespec *req, struct timespec *rem) {
  (void)rem;
  if (req)
    moos::sched_sleep_ms(
        (uint32_t)(req->tv_sec * 1000 + req->tv_nsec / 1000000));
  return 0;
}
size_t strftime(char *s, size_t max, const char *format, const struct tm *tm) {
  /* minimal: dropbear only uses it for a log timestamp */
  (void)format;
  return (size_t)snprintf(s, max, "%04d-%02d-%02d %02d:%02d:%02d",
                          tm->tm_year + 1900, tm->tm_mon + 1, tm->tm_mday,
                          tm->tm_hour, tm->tm_min, tm->tm_sec);
}

/* ---- syslog -> kernel log ---- */
void openlog(const char *ident, int option, int facility) {
  (void)ident;
  (void)option;
  (void)facility;
}
void vsyslog(int priority, const char *format, va_list ap) {
  (void)priority;
  char buf[256];
  moosk_vsnprintf(buf, sizeof(buf), format, ap);
  moos::printk("dropbear: %s\n", buf);
}
void syslog(int priority, const char *format, ...) {
  va_list ap;
  va_start(ap, format);
  vsyslog(priority, format, ap);
  va_end(ap);
}
void closelog(void) {}

/* ---- sshd glue interface ---- */

/* attach the accepted moos TCP handle as a shim socket fd; returns the fd
 * to hand to svr_session() */
int moos_sshd_shim_attach_tcp(int handle) {
  int fd = fd_alloc();
  if (fd < 0)
    return -1;
  shim_fd *f = fd_of(fd);
  f->type = FD_TCP;
  f->handle = handle;
  return fd;
}

} /* extern "C" */
