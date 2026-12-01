/* moosk pipe: a console-style in-memory file pair (read end + write
 * end) usable through ordinary fds, so a parent task can talk to its
 * children via SPAWN2 fd duplication. */
#ifndef FS_PIPE_H
#define FS_PIPE_H

#include "vfs.hh"

namespace moos {

/* Allocate a pipe and set up the two open file handles (read end in
 * *r, write end in *w). 0 on success, negative MOOSK_E* otherwise. */
int pipe_create(struct vfs_file *r, struct vfs_file *w);

} /* namespace moos */

#endif /* FS_PIPE_H */
