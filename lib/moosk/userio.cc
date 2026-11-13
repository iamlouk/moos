/* fd-1 output helpers for tiny guest programs (user-space only:
 * they write through the moosk syscall ABI). */
#include <stdarg.h>

#include "userlib.hh"
#include "moosk/printf.hh"
#include "moosk/syscall.hh"

void moosk_puts(moosk::strref s) { moosk_write(1, s.data(), s.size()); }

void moosk_puti(long v) { moosk_printf("%ld", v); }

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
