/* ELF64 loader. */
#ifndef ELF_H
#define ELF_H

#include "moosk.hh" /* moosk::strref */
namespace moos {

struct task;

/* load + spawn; argv[0] = path itself. On success *task_out is the
 * spawned task (for sched_wait_task), otherwise it is untouched. */
int elf_run(moosk::strref path, int argc, const moosk::strref *argv,
            struct task **task_out);

} /* namespace moos */

#endif /* ELF_H */
