/* ELF64 loader. */
#ifndef ELF_H
#define ELF_H
#ifdef __cplusplus
namespace moos {

struct task;

/* load + spawn; argv[0] = path itself. On success *task_out is the
 * spawned task (for sched_wait_task), otherwise it is untouched. */
int elf_run(const char *path, int argc, const char *const *argv, struct task **task_out);

} /* namespace moos */
#endif

#endif /* ELF_H */
