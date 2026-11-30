/* moosk tmpfs: in-memory filesystem backend for the VFS */
#ifndef FS_TMPFS_H
#define FS_TMPFS_H

#include "moosk/moosk.hh"

namespace moos {

/* Mount a tmpfs at abs path (e.g. "/tmp"). All tmpfs mounts share one
 * in-memory tree (the VFS mount table carries no per-instance priv).
 * 0 on success, negative MOOSK_E* otherwise. Never blocks. */
int fs_tmpfs_mount(moosk::strref path);

} /* namespace moos */

#endif /* FS_TMPFS_H */
