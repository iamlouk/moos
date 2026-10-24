/* Kernel log + panic. Supports %d %i %u %x %X %p %s %c, l/ll/z/h flags. */
#ifndef PRINTK_H
#define PRINTK_H

#include <stdbool.h>

void printk(const char *fmt, ...);
void panic(const char *fmt, ...) __attribute__((noreturn));

/* runtime debug log switch; default from -DMOOSK_DEBUG (configs),
 * toggle at runtime: shell command "debug [on|off]" */
extern bool moosk_debug;

#define pr_err(fmt, ...) printk("E: " fmt, ##__VA_ARGS__)
#define pr_warn(fmt, ...) printk("W: " fmt, ##__VA_ARGS__)
#define pr_info(fmt, ...) printk("I: " fmt, ##__VA_ARGS__)
#define pr_dbg(fmt, ...)                                                       \
  do {                                                                         \
    if (moosk_debug)                                                           \
      printk("D: " fmt, ##__VA_ARGS__);                                        \
  } while (0)

#endif /* PRINTK_H */
