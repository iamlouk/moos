/* ELF64 loader. */
#ifndef ELF_H
#define ELF_H

#include "moosk.hh" /* moosk::strref */
#include "vfs.hh"
namespace moos {

struct task;

/* load + spawn; argv[0] = path itself. On success *task_out is the
 * spawned task (for sched_wait_task), otherwise it is untouched.
 * dup_fd/dup_file (SPAWN2): the caller's open files to duplicate into
 * the child's fd table at fds 3 and 4 (dup_fd[i] = -1 = none); the
 * backend's dup op must have accepted them. NULL = no duplication. */
int elf_run(moosk::strref path, int argc, const moosk::strref *argv,
            struct task **task_out, const long *dup_fd,
            const struct vfs_file *dup_file);

} /* namespace moos */

#endif /* ELF_H */
