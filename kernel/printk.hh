/* Kernel log + panic. Supports %d %i %u %x %X %p %s %c %v, l/ll/z/h flags.
 * %v takes a moosk::strarg (ptr, len): use it for moosk::string, which is
 * not NUL-terminated. */
#ifndef PRINTK_H
#define PRINTK_H

#include <stdarg.h>
#include <stdbool.h>
namespace moos {

/* format to an emit callback (console channels other than the boot one) */
typedef void (*printk_emit_fn)(void *oarg, char c);
void vprintf_out(printk_emit_fn out, void *oarg, const char *fmt, va_list ap);

void printk(const char *fmt, ...);
void panic(const char *fmt, ...) __attribute__((noreturn));

/* runtime debug log switch; default from -DMOOSK_DEBUG (configs),
 * toggle at runtime: shell command "debug [on|off]" */
extern bool moosk_debug;

#define pr_err(fmt, ...) moos::printk("E: " fmt, ##__VA_ARGS__)
#define pr_warn(fmt, ...) moos::printk("W: " fmt, ##__VA_ARGS__)
#define pr_info(fmt, ...) moos::printk("I: " fmt, ##__VA_ARGS__)
#define pr_dbg(fmt, ...)                                                       \
  do {                                                                         \
    if (moosk_debug)                                                           \
      moos::printk("D: " fmt, ##__VA_ARGS__);                                        \
  } while (0)

} /* namespace moos */

#endif /* PRINTK_H */
