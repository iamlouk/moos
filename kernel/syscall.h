/* Kernel syscall layer: arch trap glue -> sys_call(), per-task fd table
 * + cwd, task exit cleanup. */
#ifndef SYSCALL_H
#define SYSCALL_H

#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
namespace moos {

/* arch trap dispatch calls this; returns the syscall return value */
long sys_call(long nr, long a0, long a1, long a2, long a3);

/* current task dies (moosk_exit / user fault); closes fds, frees the
 * user address space, never returns */
void task_do_exit(int code) __attribute__((noreturn));

/* resolve name against the current task's cwd into an absolute path */
int task_path(char *out, size_t cap, const char *name);

/* change / read the current task's cwd (kernel shell builtins) */
int task_chdir(const char *path);
const char *task_cwd(void);

/* user VA layout constants for the loader */
uintptr_t task_ustack_top(void);
size_t task_ustack_pages(void);

} /* namespace moos */
#endif

#endif /* SYSCALL_H */
