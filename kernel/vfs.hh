/* Minimal VFS: mount table with longest-prefix resolution over vfs_nodes.
 * A path never travels as a bare string into a backend and back out again:
 * resolution walks nodes — the mount table picks the fs (longest prefix,
 * unchanged), the backend's lookup resolves the rest of the path to a
 * vfs_node, and open handles hold the node they were opened from (as their
 * priv), so handle ops never re-resolve a path string.
 *
 * Every path is a moosk::strref (ptr + len): nothing in the VFS scans for a
 * NUL, so a path may be a slice of a longer buffer and need not be
 * terminated. There is no maximum path length: resolved paths are built in
 * an owning moosk::string that grows as needed (short paths stay in the
 * SSO buffer, so the common case still allocates nothing). */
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

/* a resolved node: what a path names inside a mounted fs. The backend's
 * lookup produces it; open consumes it into the handle. */
struct vfs_node {
  const struct vfs_ops *ops;
  void *priv; /* backend node: tmpfs tnode*, 9p fid, rust-fs path, ... */
};

/* poll(2) waiter registration: the poll syscall parks one of these per
 * polled fd on the fd's backend, and sleeps on its own single waitq; the
 * backend wakes every registered waitq on any readiness change. Guarded
 * by sched_lock (like all waitq use). */
struct vfs_poll_link {
  struct waitq *wq;
  struct vfs_poll_link *next;
};

/* open handle: ops dispatch + backend priv (the node it was opened
 * from, plus any per-open state); callers may embed */
struct vfs_file {
  const struct vfs_ops *ops;
  void *priv;
  /* the open access mode (VFS_O_ACCMODE): vfs_read/vfs_write/ftruncate
   * enforce it here once, so no backend has to know the open flags */
  uint32_t access;
};

struct vfs_ops {
  moosk::strref name;
  /* the fs root — the mount point itself — as a node. Every resolution
   * walk starts here: the mount table picks the fs (longest prefix), the
   * root node is the mount point, and lookup_at walks the rest from it. */
  int (*root)(struct vfs_node *out);
  /* resolve `rel` against the node `base` (same fs; empty rel = base
   * itself; no leading '/' required). 0 on success; the caller owns *out
   * and must release it with vfs_node_release (or hand it to open, which
   * consumes it). */
  int (*lookup_at)(struct vfs_node *base, moosk::strref rel,
                   struct vfs_node *out);
  /* open a resolved node. On success CONSUMES the node (its priv moves
   * into the handle); on failure the caller still owns and releases it. */
  int (*open)(struct vfs_node *n, uint32_t flags, struct vfs_file *out);
  /* create + open `leaf` in the resolved parent DIR node (VFS_O_CREAT) */
  int (*create_at)(struct vfs_node *dir, moosk::strref leaf, uint32_t flags,
                   struct vfs_file *out);
  /* leaf ops on a resolved parent DIR node (the VFS resolves the parent
   * of the path to a node and passes the last component as leaf) */
  int (*mkdir_at)(struct vfs_node *dir, moosk::strref leaf);
  int (*unlink_at)(struct vfs_node *dir, moosk::strref leaf);
  /* remove an EMPTY directory (rmdir); NULL = not supported (ENOSYS).
   * unlink stays file-only (a dir unlink fails with EISDIR/ENOTEMPTY). */
  int (*rmdir_at)(struct vfs_node *dir, moosk::strref leaf);
  /* rename old_leaf (in old_dir) to new_leaf (in new_dir), both dirs in
   * this fs. Replaces an existing dest (TRUNC semantics) where the fs
   * supports it. NULL = not supported: vfs_rename falls back to
   * streamed copy + unlink. */
  int (*rename_at)(struct vfs_node *old_dir, moosk::strref old_leaf,
                   struct vfs_node *new_dir, moosk::strref new_leaf);
  /* stat a resolved node */
  int (*stat)(struct vfs_node *n, struct vfs_stat *st);
  /* release a node that was looked up but not opened */
  int (*release)(struct vfs_node *n);
  /* len < 0 on error; read/write at absolute offset off */
  long (*read)(struct vfs_file *f, void *buf, size_t len, uint64_t off);
  long (*write)(struct vfs_file *f, const void *buf, size_t len, uint64_t off);
  /* iterate: returns the name length written to name (<= cap), 0 = end,
   * < 0 = error; *cookie in/out */
  long (*readdir)(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap);
  int (*fstat)(struct vfs_file *f, struct vfs_stat *st);
  /* set an open file's size: shrink drops the tail, grow zero-fills.
   * NULL = not supported (ENOSYS). */
  int (*truncate)(struct vfs_file *f, uint64_t size);
  /* a stream (pipe, socket, console) has no byte offset: seek reports
   * ESPIPE and ftruncate EINVAL, both checked once in vfs.cc */
  bool stream = false;
  int (*close)(struct vfs_file *f);
  /* optional: duplicate this open file into *out for a spawned child
   * (SPAWN2): the backend fills *out with a FRESH handle (own priv) and
   * bumps its open-end count. NULL = not shareable. */
  int (*dup)(struct vfs_file *f, struct vfs_file *out);
  /* optional poll(2) support. poll returns the ready subset of events
   * (MOOSK_POLL* bits) right now, non-blocking, and may add POLLERR/
   * POLLHUP even when not requested. NULL poll = always ready for
   * POLLIN|POLLOUT (regular files). poll_arm/poll_disarm register/
   * remove a poller's waitq (woken on any readiness change); both run
   * under sched_lock with irqs off. NULL arm = nothing to wait on (the
   * default-always-ready case). */
  unsigned (*poll)(struct vfs_file *f, unsigned events);
  void (*poll_arm)(struct vfs_file *f, struct vfs_poll_link *l);
  void (*poll_disarm)(struct vfs_file *f, struct vfs_poll_link *l);
};

/* register ops at abs path (e.g. "/"); longest prefix wins. Pure table
 * write, no backend I/O, never blocks. */
int vfs_mount(moosk::strref path, const struct vfs_ops *ops)
    MOOSK_NONNULL(2) MOOSK_NO_BLOCK;

/* where a relative path resolves from: a resolved directory node plus the
 * canonical absolute path it stands for (the calling task's cwd). A path
 * that stays below it in the same mount is walked from the node, so a deep
 * cwd costs one lookup instead of one per component; everything else (an
 * absolute path, ".." out of the base, another mount) falls back to the
 * mount-root walk. */
struct vfs_base {
  struct vfs_node *node; /* NULL: resolve every path from the mount root */
  moosk::strref path;
};

/* absolute paths only; resolution walks mount table + backend lookup.
 * out is caller-allocated (task fd table, loader, ...); 0 on success.
 * All ops-dispatching calls MAY block: backends sleep (9p waits on its
 * virtqueue via vq_xfer).
 *
 * The `_from` forms resolve `path` below `base` when they can (base may be
 * NULL, which is exactly the plain form); the plain name is the same call
 * with no base. */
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

/* resolve a path to a node without opening it. The caller owns *out and
 * must vfs_node_release it. */
int vfs_lookup_from(const struct vfs_base *base, moosk::strref path,
                    struct vfs_node *out) MOOSK_NONNULL(3) MOOSK_MAY_BLOCK;
int vfs_lookup(moosk::strref path, struct vfs_node *out)
    MOOSK_NONNULL(2) MOOSK_MAY_BLOCK;
int vfs_node_release(struct vfs_node *n) MOOSK_MAY_BLOCK;
/* stat an already-resolved node (no path re-resolution) */
int vfs_node_stat(struct vfs_node *n, struct vfs_stat *st)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;

/* handle wrappers (dispatch through the file's ops). read/write/readdir
 * return EBADF when the handle's open mode forbids the operation. */
long vfs_read(struct vfs_file *f, void *buf, size_t len, uint64_t off)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
long vfs_write(struct vfs_file *f, const void *buf, size_t len, uint64_t off)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
long vfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap)
    MOOSK_NONNULL(1, 3) MOOSK_MAY_BLOCK;
int vfs_fstat(struct vfs_file *f, struct vfs_stat *st)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
/* set a file's size. Both forms leave the caller's offset untouched and
 * report EISDIR on a directory (checked here, once), EINVAL when the handle
 * is not open for writing or is a stream, ENOSYS when the backend has no
 * truncate op. */
int vfs_ftruncate(struct vfs_file *f, uint64_t size)
    MOOSK_NONNULL(1) MOOSK_MAY_BLOCK;
/* lseek(2)-ish on an open handle: *pos is the caller's own offset (the fd
 * table's, or a wasm guest's). Returns the new offset or a negative
 * MOOSK_E*; ESPIPE on a stream, EINVAL for a bad whence or a negative
 * result, ERANGE when the result does not fit in a long. */
long vfs_seek(struct vfs_file *f, uint64_t *pos, int64_t off, int whence)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
int vfs_close(struct vfs_file *f) MOOSK_NONNULL(1) MOOSK_MAY_BLOCK;

/* poll(2) readiness of an open handle: the ready subset of events
 * (MOOSK_POLL* bits), non-blocking; NULL poll op = always ready for
 * POLLIN|POLLOUT (regular files). */
unsigned vfs_poll(struct vfs_file *f, unsigned events)
    MOOSK_NONNULL(1) MOOSK_NO_BLOCK;
/* register/remove a poller's waitq on the handle's backend; run under
 * sched_lock with irqs off. No-op when the backend has no poll_arm. */
void vfs_poll_arm(struct vfs_file *f, struct vfs_poll_link *l)
    MOOSK_NONNULL(1, 2);
void vfs_poll_disarm(struct vfs_file *f, struct vfs_poll_link *l)
    MOOSK_NONNULL(1, 2);

/* push/remove a poller link on a backend's poller list (vfs_file::priv
 * backends and console channels both keep a `struct vfs_poll_link *`
 * head). Each takes sched_lock itself, so backends' poll_arm/poll_disarm
 * ops are one-liners. */
void vfs_poll_link_push(struct vfs_poll_link **head, struct vfs_poll_link *l)
    MOOSK_NONNULL(1, 2);
void vfs_poll_link_remove(struct vfs_poll_link **head, struct vfs_poll_link *l)
    MOOSK_NONNULL(1, 2);

/* join base (cwd) and name into out, normalized ('/'-rooted, '.'/'..'
 * resolved, duplicate slashes collapsed); returns the length or a
 * negative MOOSK_E*. Pure string work, never blocks. */
long vfs_path_join(moosk::string &out, moosk::strref base,
                   moosk::strref name) MOOSK_NO_BLOCK;

} /* namespace moos */

#endif /* VFS_H */
