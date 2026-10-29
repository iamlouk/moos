/* fd-1 output helpers for tiny guest programs (user-space only:
 * they write through the moosk syscall ABI). */
#include <stdarg.h>

#include "userlib.hh"
#include "moosk/printf.hh"
#include "moosk/syscall.hh"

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
