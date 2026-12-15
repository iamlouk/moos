/* Kernel syscall layer: arch trap glue -> sys_call(), per-task fd table
 * + cwd, task exit cleanup. */
#ifndef SYSCALL_H
#define SYSCALL_H

#include <stddef.h>
#include <stdint.h>

#include "moosk/moosk.hh"
namespace moos {

/* arch trap dispatch calls this; returns the syscall return value */
long sys_call(long nr, long a0, long a1, long a2, long a3);

/* current task dies (moosk_exit / user fault); closes fds, frees the
 * user address space, never returns */
void task_do_exit(int code) __attribute__((noreturn));

/* destroy a per-task fs ctx (sched_ctx()): close every open fd (may sleep —
 * 9p clunk) and free it. Runs on EVERY task exit path — task_do_exit and
 * task_die (kernel tasks) both call it — so the ctx can never leak */
void sys_task_ctx_destroy(void *ctx);

/* resolve name against the current task's cwd into an absolute path in
 * out (replaced, grows as needed); returns its length or a negative
 * MOOSK_E* */
long task_path(moosk::string &out, moosk::strref name);

/* change / read the current task's cwd (kernel shell builtins) */
int task_chdir(moosk::strref path);
moosk::strref task_cwd(void);

/* user VA layout constants for the loader */
uintptr_t task_ustack_top(void);
size_t task_ustack_pages(void);
/* the user VA window [task_uva_base, task_uva_top): everything a user
 * pointer or an ELF segment may reference (kernel map is outside it) */
uintptr_t task_uva_base(void);
uintptr_t task_uva_top(void);

} /* namespace moos */

#endif /* SYSCALL_H */
