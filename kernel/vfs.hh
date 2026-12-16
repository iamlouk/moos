/* Minimal VFS: a mount table picks the fs (longest prefix) and the rest of
 * a path is resolved by walking nodes, so an open handle never re-resolves a
 * path string. Paths are moosk::strref, never NUL-scanned and with no length
 * cap (short resolved paths stay in moosk::string's SSO buffer). */
#ifndef VFS_H
#define VFS_H

#include <stddef.h>
#include <stdint.h>

#include "config.hh"
#include "moosk/attrs.hh"
#include "moosk/moosk.hh"
namespace moos {

#define VFS_NOFILE cfg::fs_max_fds

/* open(2)-ish flags shared by the syscall layer and backends */
#define VFS_O_RDONLY 0x00u
#define VFS_O_WRONLY 0x01u
#define VFS_O_RDWR 0x02u
#define VFS_O_ACCMODE 0x03u /* the access-mode bits; 3 is invalid */
#define VFS_O_CREAT 0x40u   /* 0100 */
#define VFS_O_DIRECTORY 0x10000u

struct vfs_stat {
  uint64_t size;
  uint32_t mode; /* unix-ish bits; S_IFDIR 0x0040000 */
};
#define VFS_S_IFMT 0170000u /* unix-ish type mask */
#define VFS_S_IFDIR 0040000u
#define VFS_S_IFREG 0100000u

struct vfs_ops;
struct waitq; /* fwd: sched.hh (which includes this file) defines it */

/* a resolved node; lookup produces it, open consumes it into the handle */
struct vfs_node {
  const struct vfs_ops *ops;
  void *priv; /* backend node: tmpfs tnode*, 9p fid, rust-fs path, ... */
};

/* poll(2) registration: one per polled fd on its backend, which wakes every
 * registered waitq on any readiness change. Guarded by sched_lock. */
struct vfs_poll_link {
  struct waitq *wq;
  struct vfs_poll_link *next;
};

/* open handle: ops + backend priv (the node it came from, plus per-open
 * state). Callers may embed. */
struct vfs_file {
  const struct vfs_ops *ops;
  void *priv;
  uint32_t access; /* VFS_O_ACCMODE, enforced once in vfs.cc */
};

struct vfs_ops {
  moosk::strref name;
  /* the mount point itself as a node: every walk starts here */
  int (*root)(struct vfs_node *out);
  /* resolve `rel` against `base` in the same fs (empty rel = base itself,
   * no leading '/' needed). The caller owns *out and must release it or hand
   * it to open, which consumes it. */
  int (*lookup_at)(struct vfs_node *base, moosk::strref rel,
                   struct vfs_node *out);
  /* open a node, CONSUMING it on success; on failure the caller releases it */
  int (*open)(struct vfs_node *n, uint32_t flags, struct vfs_file *out);
  /* create + open `leaf` in the resolved parent DIR node (VFS_O_CREAT) */
  int (*create_at)(struct vfs_node *dir, moosk::strref leaf, uint32_t flags,
                   struct vfs_file *out);
  /* leaf ops take the resolved parent dir node and the last component */
  int (*mkdir_at)(struct vfs_node *dir, moosk::strref leaf);
  int (*unlink_at)(struct vfs_node *dir, moosk::strref leaf);
  /* remove an EMPTY dir; NULL = ENOSYS. unlink stays file-only. */
  int (*rmdir_at)(struct vfs_node *dir, moosk::strref leaf);
  /* rename within one fs, replacing the dest (TRUNC) where supported.
   * NULL = vfs_rename falls back to a streamed copy + unlink. */
  int (*rename_at)(struct vfs_node *old_dir, moosk::strref old_leaf,
                   struct vfs_node *new_dir, moosk::strref new_leaf);
  /* stat a resolved node */
  int (*stat)(struct vfs_node *n, struct vfs_stat *st);
  /* release a node that was looked up but not opened */
  int (*release)(struct vfs_node *n);
  /* len < 0 on error; read/write at absolute offset off */
  long (*read)(struct vfs_file *f, void *buf, size_t len, uint64_t off);
  long (*write)(struct vfs_file *f, const void *buf, size_t len, uint64_t off);
  /* name length written to name (<= cap), 0 = end, < 0 = error; *cookie in/out
   */
  long (*readdir)(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap);
  int (*fstat)(struct vfs_file *f, struct vfs_stat *st);
  /* shrink drops the tail, grow zero-fills; NULL = ENOSYS */
  int (*truncate)(struct vfs_file *f, uint64_t size);
  /* a stream (pipe, socket, console) has no byte offset: seek reports
   * ESPIPE and ftruncate EINVAL, both checked once in vfs.cc */
  bool stream = false;
  int (*close)(struct vfs_file *f);
  /* duplicate into *out for a spawned child (SPAWN2): a fresh handle with
   * its own priv and a bumped end count. NULL = not shareable. */
  int (*dup)(struct vfs_file *f, struct vfs_file *out);
  /* the ready subset of `events` (MOOSK_POLL*), non-blocking; may report
   * POLLERR/POLLHUP unasked. NULL = always ready for POLLIN|POLLOUT.
   * poll_arm/poll_disarm add/remove a poller's waitq under sched_lock, irqs
   * off; NULL arm = nothing to wait on. */
  unsigned (*poll)(struct vfs_file *f, unsigned events);
  void (*poll_arm)(struct vfs_file *f, struct vfs_poll_link *l);
  void (*poll_disarm)(struct vfs_file *f, struct vfs_poll_link *l);
};

/* register ops at abs path (e.g. "/"); longest prefix wins. Pure table
 * write, no backend I/O, never blocks. */
int vfs_mount(moosk::strref path, const struct vfs_ops *ops)
    MOOSK_NONNULL(2) MOOSK_NO_BLOCK;

/* where a path resolves from: a resolved directory node plus the canonical
 * absolute path it stands for (the task's cwd). A path below that path in the
 * same mount — absolute or relative, the syscall layer normalizes both — is
 * walked from the node, so a deep cwd costs one lookup instead of one per
 * component. Everything else falls back to the mount-root walk: another
 * mount, and any path that leaves the base (".."), which no backend is
 * required to resolve. */
struct vfs_base {
  struct vfs_node *node; /* NULL: resolve every path from the mount root */
  moosk::strref path;
};

/* absolute, normalized paths only; out is caller-allocated. All ops calls
 * MAY block (a 9p backend waits on its virtqueue). The `_from` forms resolve
 * below `base` when they can; a NULL base is the plain form. */
int vfs_open_from(const struct vfs_base *base, moosk::strref path,
                  uint32_t flags, struct vfs_file *out)
    MOOSK_NONNULL(4) MOOSK_MAY_BLOCK;
int vfs_mkdir_from(const struct vfs_base *base,
                   moosk::strref path) MOOSK_MAY_BLOCK;
int vfs_unlink_from(const struct vfs_base *base,
                    moosk::strref path) MOOSK_MAY_BLOCK;
int vfs_rmdir_from(const struct vfs_base *base,
                   moosk::strref path) MOOSK_MAY_BLOCK;
/* rename oldp to newp: dispatches to the backend's rename_at when both
 * parents live in one fs that supports it, else streamed copy + unlink.
 * rename(x, x) is a no-op. */
int vfs_rename_from(const struct vfs_base *base, moosk::strref oldp,
                    moosk::strref newp) MOOSK_MAY_BLOCK;
int vfs_stat_from(const struct vfs_base *base, moosk::strref path,
                  struct vfs_stat *st) MOOSK_NONNULL(3) MOOSK_MAY_BLOCK;
/* path form of ftruncate: resolves and opens the file for writing */
int vfs_truncate_from(const struct vfs_base *base, moosk::strref path,
                      uint64_t size) MOOSK_MAY_BLOCK;

int vfs_open(moosk::strref path, uint32_t flags, struct vfs_file *out)
    MOOSK_NONNULL(3) MOOSK_MAY_BLOCK;
int vfs_mkdir(moosk::strref path) MOOSK_MAY_BLOCK;
int vfs_unlink(moosk::strref path) MOOSK_MAY_BLOCK;
int vfs_rmdir(moosk::strref path) MOOSK_MAY_BLOCK;
int vfs_rename(moosk::strref oldp, moosk::strref newp) MOOSK_MAY_BLOCK;
int vfs_stat(moosk::strref path, struct vfs_stat *st)
    MOOSK_NONNULL(2) MOOSK_MAY_BLOCK;
int vfs_truncate(moosk::strref path, uint64_t size) MOOSK_MAY_BLOCK;

/* resolve without opening: the caller owns *out and releases it */
int vfs_lookup_from(const struct vfs_base *base, moosk::strref path,
                    struct vfs_node *out) MOOSK_NONNULL(3) MOOSK_MAY_BLOCK;
int vfs_lookup(moosk::strref path, struct vfs_node *out)
    MOOSK_NONNULL(2) MOOSK_MAY_BLOCK;
int vfs_node_release(struct vfs_node *n) MOOSK_MAY_BLOCK;
/* stat an already-resolved node (no path re-resolution) */
int vfs_node_stat(struct vfs_node *n, struct vfs_stat *st)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;

/* handle wrappers; read/write/readdir return EBADF when the handle's open
 * mode forbids the operation */
long vfs_read(struct vfs_file *f, void *buf, size_t len, uint64_t off)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
long vfs_write(struct vfs_file *f, const void *buf, size_t len, uint64_t off)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
long vfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap)
    MOOSK_NONNULL(1, 3) MOOSK_MAY_BLOCK;
int vfs_fstat(struct vfs_file *f, struct vfs_stat *st)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
/* set a file's size, leaving the caller's offset untouched. EISDIR on a
 * directory, EINVAL when not open for writing or on a stream, ENOSYS when the
 * backend has no truncate op. */
int vfs_ftruncate(struct vfs_file *f, uint64_t size)
    MOOSK_NONNULL(1) MOOSK_MAY_BLOCK;
/* lseek(2)-ish on an open handle; *pos is the caller's own offset. ESPIPE on
 * a stream, EINVAL for a bad whence or negative result, ERANGE when the
 * result does not fit in a long. */
long vfs_seek(struct vfs_file *f, uint64_t *pos, int64_t off, int whence)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
int vfs_close(struct vfs_file *f) MOOSK_NONNULL(1) MOOSK_MAY_BLOCK;

/* poll(2) readiness of an open handle (see vfs_ops::poll) */
unsigned vfs_poll(struct vfs_file *f, unsigned events)
    MOOSK_NONNULL(1) MOOSK_NO_BLOCK;
/* register/remove a poller's waitq on the handle's backend; run under
 * sched_lock with irqs off. No-op when the backend has no poll_arm. */
void vfs_poll_arm(struct vfs_file *f, struct vfs_poll_link *l)
    MOOSK_NONNULL(1, 2);
void vfs_poll_disarm(struct vfs_file *f, struct vfs_poll_link *l)
    MOOSK_NONNULL(1, 2);

/* push/remove a poller link on a backend's list head; each takes sched_lock,
 * so a backend's poll_arm/poll_disarm ops are one-liners. */
void vfs_poll_link_push(struct vfs_poll_link **head, struct vfs_poll_link *l)
    MOOSK_NONNULL(1, 2);
void vfs_poll_link_remove(struct vfs_poll_link **head, struct vfs_poll_link *l)
    MOOSK_NONNULL(1, 2);

/* join base (cwd) and name into out: normalized ('/'-rooted, '.'/'..'
 * resolved, duplicate slashes collapsed). Length or negative MOOSK_E*. */
long vfs_path_join(moosk::string &out, moosk::strref base,
                   moosk::strref name) MOOSK_NO_BLOCK;

} /* namespace moos */

#endif /* VFS_H */
