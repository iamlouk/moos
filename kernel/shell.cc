#include <stdarg.h>
#include <stddef.h>

#include "console.hh"
#include "printk.hh"
#include "config.hh"
#include "moosk/moosk.hh"
#include "sched.hh"
#include "shell.hh"
#include "syscall.hh"
#include "time.hh"
#include "util.hh"
namespace moos {

static void con_emit(void *oarg, char c) { con_putc((struct console *)oarg, c); }

static void con_vprintf(struct console *con, const char *fmt, va_list ap) {
  con_tx_lock(con);
  vprintf_out(con_emit, con, fmt, ap);
  con_tx_unlock(con);
}

static void con_printf(struct console *con, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  con_vprintf(con, fmt, ap);
  va_end(ap);
}

/* printf on the given shell console */
void sh_printf(struct console *con, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  con_vprintf(con, fmt, ap);
  va_end(ap);
}

#define LINE_MAX 256
#define MAX_ARGS 16

/* linker-provided symbol table bounds
 * NOLINTBEGIN(bugprone-reserved-identifier) */
extern "C" const struct shell_cmd __shell_cmds_start[];
extern "C" const struct shell_cmd __shell_cmds_end[];
/* NOLINTEND(bugprone-reserved-identifier) */

SHELL_CMD("hello", "print hello world",
          [](struct console *con, int, const char *const *) -> int {
            sh_printf(con, "moosk: hello world\n");
            return 0;
          });

SHELL_CMD("uptime", "seconds since boot",
          [](struct console *con, int, const char *const *) -> int {
            uint64_t ms = time_uptime_ms();
            sh_printf(con, "uptime: %u.%03u s\n", (uint32_t)(ms / 1000),
                      (uint32_t)(ms % 1000));
            return 0;
          });

/* config [name [value]]: get/set kernel tunables at runtime */
SHELL_CMD("config", "list or set kernel tunables",
          [](struct console *con, int argc, const char *const *argv) -> int {
            if (argc == 3)
              return cfg::rt_set(argv[1], argv[2]);
            if (argc == 2) {
              char val[32];
              if (cfg::rt_get(argv[1], val, sizeof(val)))
                return MOOSK_ENOENT;
              sh_printf(con, "%s = %s\n", argv[1], val);
              return 0;
            }
            for (const cfg::rt_entry *e = cfg::rt_first(); e < cfg::rt_end();
                 e++)
              sh_printf(con, "%s.%s - %s\n", e->sec, e->name, e->desc);
            return 0;
          });

/* env [KEY[=VAL]]: list/set the current task's env-like config (inherited
 * by spawned tasks) */
SHELL_CMD("env", "list/set this task's env config (inherited on spawn)",
          [](struct console *con, int argc, const char *const *argv) -> int {
            struct task *t = sched_current();
            if (argc == 1) {
              for (unsigned i = 0; i < t->env_n; i++)
                sh_printf(con, "%s=%s\n", t->env[i].key, t->env[i].val);
              return 0;
            }
            const char *eq = strchr(argv[1], '=');
            if (eq) {
              char key[TASK_ENV_KEY_MAX];
              size_t k = (size_t)(eq - argv[1]);
              if (k >= sizeof(key))
                return MOOSK_ENAMETOOLONG;
              memcpy(key, argv[1], k);
              key[k] = '\0';
              return task_env_set(t, key, eq + 1);
            }
            const char *v = task_env_get(t, argv[1]);
            if (!v)
              return MOOSK_ENOENT;
            sh_printf(con, "%s=%s\n", argv[1], v);
            return 0;
          });

SHELL_CMD("help", "list commands",
          [](struct console *con, int, const char *const *) -> int {
            for (const struct shell_cmd *c = __shell_cmds_start;
                 c != __shell_cmds_end; c++)
              sh_printf(con, "%s: %s\n", c->name, c->help);
            return 0;
          });

/* cwd is per-task: these builtins change the shell task's cwd only,
 * never a user task's (a process can only chdir itself via the syscall) */
SHELL_CMD("cd", "change directory",
          [](struct console *con, int argc, const char *const *argv) -> int {
            const char *dir = argc > 1 ? argv[1] : "/"; /* bare cd -> root */
            int rc = task_chdir(dir);
            if (rc)
              sh_printf(con, "cd: '%s' failed: %d\n", dir, rc);
            return rc;
          });

SHELL_CMD("pwd", "print working directory",
          [](struct console *con, int, const char *const *) -> int {
            sh_printf(con, "cwd: %s\n", task_cwd());
            return 0;
          });

/* echo one already-read byte back to the terminal. The echo is a print
 * region like any other: without the tx lock it interleaves with a
 * user task's output on another hart (SMP). */
static void echo(struct console *con, const char *s) {
  con_tx_lock(con);
  con_puts(con, s);
  con_tx_unlock(con);
}

static void echo_c(struct console *con, char c) {
  con_tx_lock(con);
  con_putc(con, c);
  con_tx_unlock(con);
}

static void read_line(struct console *con, char *buf, size_t cap) {
  size_t n = 0;

  for (;;) {
    int c = con_getc(con); /* blocks the shell task */
    if (c == '\r' || c == '\n') {
      echo(con, "\r\n");
      break;
    }
    if (c == 0x7f || c == '\b') {
      if (n) {
        n--;
        echo(con, "\b \b");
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
      echo_c(con, (char)c);
    }
  }
  buf[n] = 0;
}

/* tokenize one command in place and dispatch it */
static void run_cmd(struct console *con, char *line, char *argv[MAX_ARGS]) {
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
    return;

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
    return;
  }
  int rc = found->fn(con, argc, (const char *const *)argv);
  if (rc)
    con_printf(con, "%s: rc=%d\n", found->name, rc);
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

    /* ';' separates multiple commands on one line (bootargs use this too) */
    for (char *seg = line;;) {
      char *sep = seg;
      while (*sep && *sep != ';')
        sep++;
      bool more = *sep == ';';
      *sep = 0;
      run_cmd(con, seg, argv);
      if (!more)
        break;
      seg = sep + 1;
    }
  }
}
} /* namespace moos */
