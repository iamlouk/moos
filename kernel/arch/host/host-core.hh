/* host-core.hh — the extern "C" API the Rust moos-host runner binds to.
 * The runner builds a special device-tree blob, boots the hosted moosk core
 * in-process, and drives guests through these entry points. */
#ifndef HOST_CORE_HH
#define HOST_CORE_HH

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Boot the hosted moosk core: parse the runner-built dtb, bring up the
 * host-pipe console, mount tmpfs at /tmp, create the init task.
 * Returns 0 on success. */
int moos_host_boot(const void *dtb, size_t dtb_len);

/* Dispatch one guest syscall through the hosted kernel syscall layer
 * (kernel/syscall.cc sys_call). This is what the guest's syscall shim
 * calls; the runner uses it for driver-level calls too. */
long moos_host_syscall(long nr, long a0, long a1, long a2, long a3);

/* Runner callback: execute a loaded user task (entry point at its user
 * stack pointer sp) and return its exit code. Guest exit unwinds through
 * the hosted task-exit path back into the wait that invoked this. */
typedef long (*moos_host_run_task_fn)(uintptr_t entry, uintptr_t argc,
                                      uintptr_t argv, void *arg);
void moos_host_set_run_task(moos_host_run_task_fn fn, void *arg);

/* Call the guest entry in-process with the host calling convention:
 * entry(argc, argv) on the host stack (noreturn: the guest leaves via
 * moos_host_syscall(MOOSK_SYS_EXIT)). */
void moos_host_call_guest(uintptr_t entry, uintptr_t argc, uintptr_t argv)
    __attribute__((noreturn));

/* Load + run a moosk user ELF from the hosted VFS (path is a moosk path,
 * e.g. "/share/tests"); argv is an array of (ptr,len) pairs.
 * Returns the guest's exit code, or a negative MOOSK_E* on load failure. */
long moos_host_run_elf(const char *path, size_t path_len, int argc,
                       const char *const *argv, const size_t *argv_lens);

/* Mount a host directory at a moosk VFS path (the 9p-share equivalent). */
int moos_host_mount_hostfs(const char *host_dir, size_t host_dir_len,
                           const char *mnt, size_t mnt_len);

/* Mount the in-memory tmpfs at /tmp (done by boot; exposed for tests). */
int moos_host_mount_tmpfs(const char *mnt, size_t mnt_len);

/* The current task's ELF load base delta inside the hosted user window
 * (0 for the init task): the guest syscall trampoline slot lives at
 * guest_sym + delta, so the runner patches it per guest load — this is
 * what makes nested/duplicate guest spawns work in-process. */
uint64_t moos_host_load_delta(void);

#ifdef __cplusplus
}
#endif

#endif /* HOST_CORE_HH */
