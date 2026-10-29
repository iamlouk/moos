/* Kernel-space built-in shell with linker-section command registry. */
#ifndef SHELL_H
#define SHELL_H

#include "console.h"
#ifdef __cplusplus
namespace moos {

struct shell_cmd {
  const char *name;
  const char *help;
  /* con is the console of the shell invoking the command (for output) */
  int (*fn)(struct console *con, int argc, const char *const *argv);
};

/* Registers _fn as command _name; place in any .cc file. */
#define SHELL_CMD(_name, _help, _fn)                                           \
  static const struct shell_cmd __shell_cmd_##_fn                              \
      __attribute__((used, section(".shell_cmds"))) = {                        \
          .name = _name,                                                       \
          .help = _help,                                                       \
          .fn = _fn,                                                           \
  }

/* run an interactive shell on console channel con */
void shell_run(struct console *con);
/* printf on the given console, tx-locked */
void sh_printf(struct console *con, const char *fmt, ...);

} /* namespace moos */
#endif

#endif /* SHELL_H */
