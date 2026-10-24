/* Kernel-space built-in shell with linker-section command registry. */
#ifndef SHELL_H
#define SHELL_H

struct shell_cmd {
  const char *name;
  const char *help;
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

void shell_run(void);

#endif /* SHELL_H */
