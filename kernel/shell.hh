/* Kernel-space built-in shell with linker-section command registry. */
#ifndef SHELL_H
#define SHELL_H

#include "console.hh"
#include "moosk/moosk.hh"
namespace moos {

struct shell_cmd {
  moosk::strref name;
  moosk::strref help;
  /* con is the console of the shell invoking the command (for output);
   * argv are slices of the input line, not NUL-terminated */
  int (*fn)(struct console *con, int argc, const moosk::strref *argv);
};

/* Registers _fn as command _name; place in any .cc file. _fn is always an
 * inline non-capturing lambda written at the registration site — a command
 * body belongs next to its name/help, not in a separate static function.
 * The symbol name uses __COUNTER__ so several lambdas can live in one TU. */
#define MOOSK_SHELL_CAT_(_a, _b) _a##_b
#define MOOSK_SHELL_CAT(_a, _b) MOOSK_SHELL_CAT_(_a, _b)
#define MOOSK_SHELL_SECTION section(".shell_cmds")
#define SHELL_CMD(_name, _help, _fn)                                           \
  static const struct shell_cmd MOOSK_SHELL_CAT(__shell_cmd_, __COUNTER__)     \
      __attribute__((used, MOOSK_SHELL_SECTION)) = {                           \
          .name = _name,                                                       \
          .help = _help,                                                       \
          .fn = _fn,                                                           \
  }

/* run an interactive shell on console channel con */
void shell_run(struct console *con);
/* run a shell that first executes `npre` kernel-synthesized input lines
 * (bootargs, ci-wasm): they are read before any byte the channel delivers, so
 * a first typed/scripted line can never overtake them */
void shell_run_pre(struct console *con, const moosk::strref *pre,
                   unsigned npre);

struct task;
/* Kernel-space shell task entries — plain tasks, created from kmain with
 * an ordinary task_create (no special task kind): the boot shell, and the
 * second shell on the virtio-serial console. The console to serve is the
 * one the task inherited at creation (sched_con), except the vserial shell
 * which switches to its probed port. */
void shell_boot_task(struct task *t);
void shell_vserial_task(struct task *t);
/* printf on the given console, tx-locked (one tx region per call) */
void sh_printf(struct console *con, const char *fmt, ...);
/* printf on the given console with the caller's tx region already held:
 * a line emitted as several sh_printf calls is NOT atomic (see
 * console.hh), so a multi-part line takes the region once and uses this */
void sh_printf_locked(struct console *con, const char *fmt, ...)
    MOOSK_REQUIRES(&con->tx);

} /* namespace moos */

#endif /* SHELL_H */
