/* Kernel syscall layer: arch trap glue -> sys_call(), per-task fd table
 * + cwd, task exit cleanup. */
#ifndef SYSCALL_H
#define SYSCALL_H

#include <stddef.h>
#include <stdint.h>

#include "moosk/moosk.hh"
#include "moosk/syscall.hh" /* MOOSK_POLL* event bits */
#include "vfs.hh"           /* struct vfs_file, struct vfs_poll_link */
namespace moos {

struct console; /* fwd: console.hh */

/* arch trap dispatch calls this; returns the syscall return value */
long sys_call(long nr, long a0, long a1, long a2, long a3);

/* cap on entries per kernel-internal poll call (stack copy on callers) */
#define MOOSK_KPOLL_MAX_ENTS cfg::syscall_kpoll_max_ents

enum moosk_kpoll_kind {
  MOOSK_KPOLL_VFS,
  MOOSK_KPOLL_STDIN,
  MOOSK_KPOLL_STDOUT,
  MOOSK_KPOLL_BAD
};

/* one polled source for moos_kpoll: an open vfs_file handle or the task
 * console. Callers fill kind/events/f/con; moos_kpoll fills revents. */
struct moosk_kpoll_ent {
  enum moosk_kpoll_kind kind;
  unsigned events;           /* requested MOOSK_POLL* mask */
  unsigned revents;          /* ready mask, filled by moos_kpoll */
  struct vfs_file *f;        /* MOOSK_KPOLL_VFS */
  struct console *con;       /* MOOSK_KPOLL_STDIN */
  struct vfs_poll_link link; /* one per entry: the same fd twice is fine */
};

/* kernel-internal poll over already-resolved sources (shared by the
 * poll/ppoll syscalls and in-kernel WASI poll_oneoff): checks readiness,
 * and when nothing is ready parks on ONE private waitq armed on every
 * entry (a real block, no busy-wait). timeout_ms: <0 forever, 0 =
 * nonblocking single pass, n == 0 = pure timeout sleep. Returns the
 * number of entries with nonzero revents (or a negative MOOSK_E*). */
long moos_kpoll(struct moosk_kpoll_ent *ents, unsigned n, long timeout_ms);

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

/* the current task's cwd as a VFS resolution base: every path op resolves
 * below this node instead of walking the whole absolute path from the
 * mount root (see vfs_base in vfs.hh) */
void task_vfs_base(struct vfs_base *base);

/* change / read the current task's cwd (kernel shell builtins) */
int task_chdir(moosk::strref path);
moosk::strref task_cwd(void);

/* the platform's user VA window [task_uva_base, task_uva_top): everything a
 * user pointer or an ELF segment may reference (the kernel map is outside
 * it, which is what makes uvirt_check a security boundary) */
uintptr_t task_uva_base(void);
uintptr_t task_uva_top(void);
/* user VA layout, as offsets from an image's placement base: the stack top
 * (grown down) and the anonymous mmap area (grown up) */
uintptr_t task_ustack_offset(void);
size_t task_ustack_pages(void);
uintptr_t task_mmap_offset(void);
size_t task_mmap_max(void);

} /* namespace moos */

#endif /* SYSCALL_H */
