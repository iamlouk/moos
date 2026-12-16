#include <stdarg.h>
#include <stddef.h>

#include "config.hh"
#include "console.hh"
#include "dtb.hh"
#include "hal.hh"
#include "printk.hh"
#include "moosk/moosk.hh"
#include "sched.hh"
#include "shell.hh"
#include "syscall.hh"
#include "time.hh"
#include "util.hh"
#if MOOSK_CFG_DRIVERS_P9
#include "fs/9p/9p.hh"
#endif
#if MOOSK_CFG_DRIVERS_HOSTFS
#include "arch/host/hostfs.hh"
#endif
#include "fs/tmpfs.hh"
#if MOOSK_CFG_DRIVERS_VSERIAL
#include "drivers/virtio/vserial.hh"
#endif
namespace moos {

static void con_emit(void *oarg, char c) {
  con_putc((struct console *)oarg, c);
}

static void con_vprintf(struct console *con, const char *fmt, va_list ap) {
  moosk::guard<sleep_lock> g(&con->tx);
  vprintf_out(con_emit, con, fmt, ap);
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

/* printf on the given shell console with the caller's tx region held */
void sh_printf_locked(struct console *con, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  vprintf_out(con_emit, con, fmt, ap);
  va_end(ap);
}

static constexpr unsigned LINE_MAX = cfg::shell_line_max;
static constexpr unsigned MAX_ARGS = cfg::shell_max_args;

/* linker-provided symbol table bounds
 * NOLINTBEGIN(bugprone-reserved-identifier) */
extern "C" const struct shell_cmd __shell_cmds_start[];
extern "C" const struct shell_cmd __shell_cmds_end[];
/* NOLINTEND(bugprone-reserved-identifier) */

SHELL_CMD("hello", "print hello world",
          [](struct console *con, int, const moosk::strref *) -> int {
            sh_printf(con, "moosk: hello world\n");
            return 0;
          });

SHELL_CMD("uptime", "seconds since boot",
          [](struct console *con, int, const moosk::strref *) -> int {
            uint64_t ms = time_uptime_ms();
            sh_printf(con, "uptime: %u.%03u s\n", (uint32_t)(ms / MSEC_PER_SEC),
                      (uint32_t)(ms % MSEC_PER_SEC));
            return 0;
          });

/* config [name [value]]: get/set kernel tunables at runtime */
SHELL_CMD("config", "list or set kernel tunables",
          [](struct console *con, int argc, const moosk::strref *argv) -> int {
            if (argc == 3)
              return cfg::rt_set(argv[1], argv[2]);
            if (argc == 2) {
              char val[32];
              long n = cfg::rt_get(argv[1], val, sizeof(val));
              if (n < 0)
                return (int)n;
              sh_printf(con, "%v = %v\n", argv[1].arg(),
                        moosk::strarg{val, (unsigned)n});
              return 0;
            }
            for (const cfg::rt_entry *e = cfg::rt_first(); e < cfg::rt_end();
                 e++) {
              char val[32];
              long n = cfg::rt_read(e, val, sizeof(val));
              if (n < 0)
                continue;
              sh_printf(con, "%v.%v = %v - %v\n", e->sec.arg(), e->name.arg(),
                        moosk::strarg{val, (unsigned)n}, e->desc.arg());
            }
            for (const moosk_cfg_static_ent *e = cfg::ct_first();
                 e < cfg::ct_end(); e++)
              sh_printf(con, "%v.%v = %v (compile-time)\n", e->sec.arg(),
                        e->name.arg(), e->value.arg());
            return 0;
          });

/* env [-u KEY | KEY[=VAL]]: list/set/unset the current task's env-like
 * config (inherited by spawned tasks) */
SHELL_CMD("env", "list/set/unset this task's env config (inherited on spawn)",
          [](struct console *con, int argc, const moosk::strref *argv) -> int {
            struct task *t = sched_current();
            if (argc == 1) {
              for (unsigned i = 0; i < t->env.size(); i++)
                sh_printf(con, "%v=%v\n", t->env[i].key.arg(),
                          t->env[i].val.arg());
              return 0;
            }
            if (argc == 3 && argv[1] == "-u")
              return task_env_set(t, argv[2], moosk::strref());
            unsigned eq = argv[1].find('=');
            if (eq < argv[1].size())
              return task_env_set(t, argv[1].slice(0, eq),
                                  argv[1].slice(eq + 1));
            moosk::strref v = task_env_get(t, argv[1]);
            if (!v.data())
              return MOOSK_ENOENT;
            sh_printf(con, "%v=%v\n", argv[1].arg(), v.arg());
            return 0;
          });

SHELL_CMD("help", "list commands",
          [](struct console *con, int, const moosk::strref *) -> int {
            for (const struct shell_cmd *c = __shell_cmds_start;
                 c != __shell_cmds_end; c++)
              sh_printf(con, "%v: %v\n", c->name.arg(), c->help.arg());
            return 0;
          });

/* cwd is per-task: these builtins change the shell task's cwd only,
 * never a user task's (a process can only chdir itself via the syscall) */
SHELL_CMD("cd", "change directory",
          [](struct console *con, int argc, const moosk::strref *argv) -> int {
            /* bare cd -> root */
            moosk::strref dir = argc > 1 ? argv[1] : moosk::strref("/");
            int rc = task_chdir(dir);
            if (rc)
              sh_printf(con, "cd: '%v' failed: %d\n", dir.arg(), rc);
            return rc;
          });

SHELL_CMD("pwd", "print working directory",
          [](struct console *con, int, const moosk::strref *) -> int {
            sh_printf(con, "cwd: %v\n", task_cwd().arg());
            return 0;
          });

/* echo one already-read byte back to the terminal. The echo is a print
 * region like any other: without the tx lock it interleaves with a
 * user task's output on another hart (SMP). */
static void echo(struct console *con, moosk::strref s) {
  moosk::guard<sleep_lock> g(&con->tx);
  con_puts(con, s);
}

static void echo_c(struct console *con, char c) {
  moosk::guard<sleep_lock> g(&con->tx);
  con_putc(con, c);
}

/* read one line into buf; returns its length (buf is not NUL-terminated) */
static size_t read_line(struct console *con, char *buf, size_t cap) {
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
    if (n < cap) {
      buf[n++] = (char)c;
      echo_c(con, (char)c);
    }
  }
  return n;
}

/* split one command into space-separated tokens (slices of line, no NULs
 * written) and dispatch it */
static void run_cmd(struct console *con, moosk::strref line) {
  moosk::strref argv[MAX_ARGS];
  int argc = 0;
  moosk::strref p = line;
  while (!p.empty() && argc < (int)MAX_ARGS) {
    while (!p.empty() && p[0] == ' ')
      p = p.slice(1);
    if (p.empty())
      break;
    unsigned end = p.find(' ');
    argv[argc++] = p.slice(0, end);
    p = p.slice(end);
  }
  if (!argc)
    return;

  const struct shell_cmd *found = NULL;
  for (const struct shell_cmd *c = __shell_cmds_start; c != __shell_cmds_end;
       c++) {
    if (c->name == argv[0]) {
      found = c;
      break;
    }
  }
  if (!found) {
    con_printf(con, "moosk: unknown command '%v'\n", argv[0].arg());
    return;
  }
  int rc = found->fn(con, argc, argv);
  if (rc)
    con_printf(con, "%v: rc=%d\n", found->name.arg(), rc);
}

/* lookup takes the first hit, so a duplicate name silently shadows a command */
static void shell_check_cmds(void) {
  for (const struct shell_cmd *a = __shell_cmds_start; a != __shell_cmds_end;
       a++)
    for (const struct shell_cmd *b = a + 1; b != __shell_cmds_end; b++)
      if (a->name == b->name)
        panic("shell: duplicate command name '%v'\n", a->name.arg());
}

/* ';' separates multiple commands on one line (bootargs use this too) */
static void run_line(struct console *con, moosk::strref rest) {
  for (;;) {
    unsigned sep = rest.find(';');
    bool more = sep < rest.size();
    run_cmd(con, rest.slice(0, sep));
    if (!more)
      break;
    rest = rest.slice(sep + 1);
  }
}

void shell_run(struct console *con) { shell_run_pre(con, NULL, 0); }

void shell_run_pre(struct console *con, const moosk::strref *pre,
                   unsigned npre) {
  char line[LINE_MAX];

  shell_check_cmds();
  sched_set_con(con);
  con_printf(con, "moosk: shell, 'help' lists commands\n");
  unsigned next = 0;
  for (;;) {
    con_printf(con, "moosk:%v> ", task_cwd().arg());
    /* start-up lines run before anything the channel delivers; echoing them
     * here (not through the rx ring) is what makes that order guaranteed */
    if (next < npre) {
      con_printf(con, "%v\r\n", pre[next].arg());
      run_line(con, pre[next++]);
      continue;
    }
    size_t n = read_line(con, line, sizeof(line));
    run_line(con, moosk::strref(line, (unsigned)n));
  }
}

/* kernel task: the boot shell. Plain task created from kmain with
 * task_create: seed this task's env config from the dhall `extra` list,
 * mount the default shares, auto-run /chosen/bootargs (QEMU -append, ';'-
 * separated, as if typed), then serve the console this task inherited at
 * creation. When /chosen/moos,ci-wasm names a wasm module (CI device tree),
 * run it and power off right after — QEMU exits on the virt test device. */
void shell_boot_task(struct task *t) {
  for (unsigned i = 0; i < MOOSK_CFG_EXTRA_N; i++)
    task_env_set(t, moosk_cfg_extra[i][0], moosk_cfg_extra[i][1]);
#if MOOSK_CFG_DRIVERS_P9
  if (cfg::drivers_p9)
    fs9p_auto_mount(dtb_root());
#endif
#if MOOSK_CFG_DRIVERS_HOSTFS
  if (cfg::drivers_hostfs)
    fs_hostfs_auto_mount(dtb_root());
#endif
  fs_tmpfs_mount("/tmp"); /* in-memory scratch, always present */
  struct console *con = sched_con();
  /* start-up input lines, run by shell_run_pre before the channel is read */
  static char ci_line[LINE_MAX];
  moosk::strref pre[2];
  unsigned npre = 0;
  moosk::strref bootargs = dtb_bootargs();
  if (!bootargs.empty()) {
    printk("moosk: bootargs: %v\n", bootargs.arg());
    pre[npre++] = bootargs;
  }
  moosk::strref ci_wasm = dtb_ci_wasm();
  if (!ci_wasm.empty()) {
    printk("moosk: ci-wasm: %v\n", ci_wasm.arg());
    /* synthesized as shell input, exactly like bootargs: run, then poweroff */
    static constexpr moosk::strref CI_PREFIX = "run-wasm ";
    static constexpr moosk::strref CI_SUFFIX = "; poweroff";
    if (CI_PREFIX.size() + ci_wasm.size() + CI_SUFFIX.size() < LINE_MAX) {
      unsigned n = 0;
      memcpy(ci_line, CI_PREFIX.data(), CI_PREFIX.size());
      n = CI_PREFIX.size();
      memcpy(ci_line + n, ci_wasm.data(), ci_wasm.size());
      n += ci_wasm.size();
      memcpy(ci_line + n, CI_SUFFIX.data(), CI_SUFFIX.size());
      n += CI_SUFFIX.size();
      pre[npre++] = moosk::strref(ci_line, n);
    } else {
      pr_warn("moosk: ci-wasm path too long, not auto-run\n");
    }
  }
  shell_run_pre(con, pre, npre);
}

#if MOOSK_CFG_DRIVERS_VSERIAL
/* kernel task: a second shell on the virtio-serial console. The port is
 * probed in kmain, so this task only exists when there is a device to
 * serve — spawning it unconditionally made it allocate a stack and die
 * immediately on every board without virtio-serial. */
void shell_vserial_task(struct task *t) {
  (void)t;
  shell_run(hal::virtio_serial::vserial_init());
}
#endif
} /* namespace moos */
