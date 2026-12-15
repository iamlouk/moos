/* kernel/arch/host — the "host machine" the moosk kernel core runs on inside
 * the moos-host runner process. This header is shared by the host-arch TUs;
 * the extern "C" API the Rust runner binds to lives in host-core.hh. */
#ifndef HOST_GLUE_HH
#define HOST_GLUE_HH

#include <stddef.h>
#include <stdint.h>

#include "sched.hh"

namespace moos {

/* the hosted core's single task context (host-sched.cc) */
struct task *host_current(void);
void host_set_current(struct task *t);

/* run_task callback registered by the Rust runner: executes a loaded user
 * task (entry at its user sp) and returns the exit code; guest exit unwinds
 * through host_task_exit's longjmp back into host_run_wait */
using host_run_task_fn = long (*)(uintptr_t entry, uintptr_t argc,
                                  uintptr_t argv, void *arg);
void host_set_run_task(host_run_task_fn fn, void *arg);
/* wait for the task with numeric id: runs it via the run_task callback */
long host_wait_task(uint64_t id);
/* noreturn: current task exits with code (unwinds to host_wait_task) */
void host_task_exit(int code) __attribute__((noreturn));

/* host-pipe console (host-console.cc): channel 0 backed by host fds */
void host_console_init(int in_fd, int out_fd, int err_fd);
/* feed the boot channel's rx ring from the host input fd (waitq pump) */
void host_console_pump(unsigned timeout_ms);
/* mount a host directory at a moosk VFS path (the 9p-share equivalent) */
int host_mount_hostfs(moosk::strref host_dir, moosk::strref mnt);

} /* namespace moos */

#endif /* HOST_GLUE_HH */
