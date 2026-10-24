/* ELF64 loader. */
#ifndef ELF_H
#define ELF_H

/* load + spawn; argv[0] = path itself */
int elf_run(const char *path, int argc, char **argv);

#endif /* ELF_H */
