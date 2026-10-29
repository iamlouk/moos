/* Kernel-space built-in shell with linker-section command registry. */
#ifndef SHELL_H
#define SHELL_H

#include "console.h"
#ifdef __cplusplus
namespace moos {

struct shell_cmd {
  const char *name;
  const char *help;

  // FIXME: Instead of sh_printf, here this should pass a console ops table in,
  // and there should be a sh_printf helper that is based on the console ops.
  // Also I want strict consistent use of `const` everywhere where possible,
  // so e.g. here argv should be const.
  int (*fn)(int argc, char **argv);
};

/* Registers _fn as command _name; place in any .c file. */
#define SHELL_CMD(_name, _help, _fn)                                           \
  static const struct shell_cmd __shell_cmd_##_fn                              \
      __attribute__((used, section(".shell_cmds"))) = {                        \
          .name = _name,                                                       \
          .help = _help,                                                       \
          .fn = _fn,                                                           \
  }

/* run an interactive shell on console channel con */
void shell_run(struct console *con);
/* printf on the current task's interactive console (shell commands) */
void sh_printf(const char *fmt, ...);

} /* namespace moos */
#endif

#endif /* SHELL_H */
