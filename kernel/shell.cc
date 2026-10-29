#include <stdarg.h>
#include <stddef.h>

#include "console.h"
#include "printk.h"
#include "sched.h"
#include "shell.h"
#include "syscall.h"
#include "time.h"
#include "util.h"
namespace moos {

/* shell printf: formatted output to this shell's console channel */
static void con_emit(void *oarg, char c) { con_putc((struct console *)oarg, c); }

static void con_printf(struct console *con, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  con_tx_lock(con);
  vprintf_out(con_emit, con, fmt, ap);
  con_tx_unlock(con);
  va_end(ap);
}

/* printf on the CURRENT task's interactive console (shell commands) */
void sh_printf(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  struct console *con = sched_con();
  con_tx_lock(con);
  vprintf_out(con_emit, con, fmt, ap);
  con_tx_unlock(con);
  va_end(ap);
}

#define LINE_MAX 256
#define MAX_ARGS 16

/* linker-provided symbol table bounds
 * NOLINTBEGIN(bugprone-reserved-identifier) */
extern "C" const struct shell_cmd __shell_cmds_start[];
extern "C" const struct shell_cmd __shell_cmds_end[];
/* NOLINTEND(bugprone-reserved-identifier) */

static int cmd_hello(int argc, char **argv) {
  (void)argc;
  (void)argv;
  sh_printf("moosk: hello world\n");
  return 0;
}
SHELL_CMD("hello", "print hello world", cmd_hello);

static int cmd_uptime(int argc, char **argv) {
  uint64_t ms = time_uptime_ms();
  (void)argc;
  (void)argv;
  sh_printf("uptime: %u.%03u s\n", (uint32_t)(ms / 1000),
            (uint32_t)(ms % 1000));
  return 0;
}
SHELL_CMD("uptime", "seconds since boot", cmd_uptime);

static int cmd_help(int argc, char **argv) {
  (void)argc;
  (void)argv;
  for (const struct shell_cmd *c = __shell_cmds_start; c != __shell_cmds_end;
       c++)
    sh_printf("%s: %s\n", c->name, c->help);
  return 0;
}
SHELL_CMD("help", "list commands", cmd_help);

/* cwd is per-task: these builtins change the shell task's cwd only,
 * never a user task's (a process can only chdir itself via the syscall) */
static int cmd_cd(int argc, char **argv) {
  const char *dir = argc > 1 ? argv[1] : "/"; /* bare cd -> root */
  int rc = task_chdir(dir);
  if (rc)
    sh_printf("cd: '%s' failed: %d\n", dir, rc);
  return rc;
}
SHELL_CMD("cd", "change directory", cmd_cd);

static int cmd_pwd(int argc, char **argv) {
  (void)argc;
  (void)argv;
  sh_printf("cwd: %s\n", task_cwd());
  return 0;
}
SHELL_CMD("pwd", "print working directory", cmd_pwd);

static void read_line(struct console *con, char *buf, size_t cap) {
  size_t n = 0;

  for (;;) {
    int c = con_getc(con); /* blocks the shell task */
    if (c == '\r' || c == '\n') {
      con_puts(con, "\r\n");
      break;
    }
    if (c == 0x7f || c == '\b') {
      if (n) {
        n--;
        con_puts(con, "\b \b");
      }
      continue;
    }
    if (c == 0x1b) { /* escape sequence (arrow keys etc.): swallow it */
      int e = con_getc(con);
      if (e == '[') /* CSI: consume up to the final byte (0x40..0x7e) */
        while ((e = con_getc(con)) >= 0 && !(e >= 0x40 && e <= 0x7e)) {
        }
      continue;
    }
    if (n + 1 < cap) {
      buf[n++] = (char)c;
      con_putc(con, (char)c);
    }
  }
  buf[n] = 0;
}

void shell_run(struct console *con) {
  char line[LINE_MAX];
  char *argv[MAX_ARGS];

  sched_set_con(con);
  con_printf(con, "moosk: shell, 'help' lists commands\n");
  for (;;) {
    const char *cwd = task_cwd();
    con_printf(con, "moosk:%s> ", cwd ? cwd : "/");
    read_line(con, line, sizeof(line));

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
      con_printf(con, "moosk: unknown command '%s'\n", argv[0]);
      continue;
    }
    int rc = found->fn(argc, argv);
    if (rc)
      con_printf(con, "%s: rc=%d\n", found->name, rc);
  }
}
} /* namespace moos */
