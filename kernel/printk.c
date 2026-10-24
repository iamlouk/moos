#include <stdarg.h>
#include <stdint.h>

#include "arch/rv64/hal.h"
#include "console.h"
#include "printk.h"

static void putnum(unsigned long long v, unsigned base, int upper, int width,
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
    console_putc(pad);
  while (n)
    console_putc(buf[--n]);
}

static void kvprintf(const char *fmt, va_list ap) {
  while (*fmt) {
    if (*fmt != '%') {
      console_putc(*fmt++);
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
      console_putc('%');
      break;
    case 'c':
      console_putc((char)va_arg(ap, int));
      break;
    case 's': {
      const char *s = va_arg(ap, const char *);
      console_puts(s ? s : "(null)");
      break;
    }
    case 'd':
    case 'i': {
      long long v = big ? va_arg(ap, long long) : va_arg(ap, int);
      unsigned long long u;
      if (v < 0) {
        console_putc('-');
        u = (unsigned long long)(-(v + 1)) + 1;
      } else {
        u = (unsigned long long)v;
      }
      putnum(u, 10, 0, width, pad);
      break;
    }
    case 'u':
      putnum(big ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned), 10, 0,
             width, pad);
      break;
    case 'x':
      putnum(big ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned), 16, 0,
             width, pad);
      break;
    case 'X':
      putnum(big ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned), 16, 1,
             width, pad);
      break;
    case 'p':
      console_puts("0x");
      putnum((unsigned long)va_arg(ap, void *), 16, 0, 0, '0');
      break;
    default:
      console_putc('%');
      if (*fmt)
        console_putc(*fmt);
      break;
    }
    fmt++;
  }
}

void printk(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  kvprintf(fmt, ap);
  va_end(ap);
}

void panic(const char *fmt, ...) {
  va_list ap;

  printk("PANIC: ");
  va_start(ap, fmt);
  kvprintf(fmt, ap);
  va_end(ap);
  printk("\n");

  hal_csr_clear(mstatus, MSTATUS_MIE);
  for (;;)
    hal_idle();
}
