#include <stddef.h>

#include "arch/rv64/hal.h"
#include "console.h"
#include "printk.h"
#include "shell.h"
#include "time.h"
#include "util.h"

#define LINE_MAX 256
#define MAX_ARGS 16

extern const struct shell_cmd __shell_cmds_start[];
extern const struct shell_cmd __shell_cmds_end[];

static int cmd_hello(int argc, char **argv) {
  (void)argc;
  (void)argv;
  printk("moosk: hello world\n");
  return 0;
}
SHELL_CMD("hello", "print hello world", cmd_hello);

static int cmd_uptime(int argc, char **argv) {
  uint64_t ms = time_uptime_ms();
  (void)argc;
  (void)argv;
  printk("uptime: %u.%03u s\n", (uint32_t)(ms / 1000), (uint32_t)(ms % 1000));
  return 0;
}
SHELL_CMD("uptime", "seconds since boot", cmd_uptime);

static int cmd_help(int argc, char **argv) {
  (void)argc;
  (void)argv;
  for (const struct shell_cmd *c = __shell_cmds_start; c != __shell_cmds_end;
       c++)
    printk("%s: %s\n", c->name, c->help);
  return 0;
}
SHELL_CMD("help", "list commands", cmd_help);

static void read_line(char *buf, size_t cap) {
  size_t n = 0;

  for (;;) {
    int c = console_getc_nb();
    if (c < 0) {
      hal_idle(); /* wfi: wake on uart rx irq */
      continue;
    }
    if (c == '\r' || c == '\n') {
      console_puts("\r\n");
      break;
    }
    if (c == 0x7f || c == '\b') {
      if (n) {
        n--;
        console_puts("\b \b");
      }
      continue;
    }
    if (n + 1 < cap) {
      buf[n++] = (char)c;
      console_putc((char)c);
    }
  }
  buf[n] = 0;
}

void shell_run(void) {
  char line[LINE_MAX];
  char *argv[MAX_ARGS];

  printk("moosk: shell, 'help' lists commands\n");
  for (;;) {
    printk("moosk> ");
    read_line(line, sizeof(line));

    /* tokenize in place */
    int argc = 0;
    char *p = line;
    while (*p && argc < MAX_ARGS) {
      while (*p == ' ')
        p++;
      if (!*p)
        break;
      argv[argc++] = p;
      while (*p && *p != ' ')
        p++;
      if (*p)
        *p++ = 0;
    }
    if (!argc)
      continue;

    const struct shell_cmd *found = NULL;
    for (const struct shell_cmd *c = __shell_cmds_start; c != __shell_cmds_end;
         c++) {
      if (!strcmp(c->name, argv[0])) {
        found = c;
        break;
      }
    }
    if (!found) {
      pr_err("moosk: unknown command '%s'\n", argv[0]);
      continue;
    }
    int rc = found->fn(argc, argv);
    if (rc)
      pr_err("%s: rc=%d\n", found->name, rc);
  }
}
