/* Minimal VFS: mount table with longest-prefix resolution, file handles
 * with per-open offset state owned by the caller (task fd table).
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

#include "moosk/attrs.hh"
#include "moosk/moosk.hh"
namespace moos {

#define VFS_NOFILE 8

/* open(2)-ish flags shared by the syscall layer and backends */
#define VFS_O_RDONLY 0x00u
#define VFS_O_WRONLY 0x01u
#define VFS_O_RDWR 0x02u
#define VFS_O_CREAT 0x40u /* 0100 */
#define VFS_O_DIRECTORY 0x10000u

struct vfs_stat {
  uint64_t size;
  uint32_t mode; /* unix-ish bits; S_IFDIR 0x0040000 */
};
#define VFS_S_IFDIR 0040000u

struct vfs_ops;

/* open handle: ops dispatch + backend priv; callers may embed */
struct vfs_file {
  const struct vfs_ops *ops;
  void *priv;
};

struct vfs_ops {
  moosk::strref name;
  /* path is relative to the mount point, no leading '/' */
  int (*open)(moosk::strref path, uint32_t flags, struct vfs_file *out);
  int (*mkdir)(moosk::strref path);
  int (*unlink)(moosk::strref path);
  int (*stat)(moosk::strref path, struct vfs_stat *st);
  /* len < 0 on error; read/write at absolute offset off */
  long (*read)(struct vfs_file *f, void *buf, size_t len, uint64_t off);
  long (*write)(struct vfs_file *f, const void *buf, size_t len, uint64_t off);
  /* iterate: returns the name length written to name (<= cap), 0 = end,
   * < 0 = error; *cookie in/out */
  long (*readdir)(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap);
  int (*fstat)(struct vfs_file *f, struct vfs_stat *st);
  int (*close)(struct vfs_file *f);
  /* optional: duplicate this open file into *out for a spawned child
   * (SPAWN2): the backend fills *out with a FRESH handle (own priv) and
   * bumps its open-end count. NULL = not shareable. */
  int (*dup)(struct vfs_file *f, struct vfs_file *out);
};

/* register ops at abs path (e.g. "/"); longest prefix wins. Pure table
 * write, no backend I/O, never blocks. */
int vfs_mount(moosk::strref path, const struct vfs_ops *ops)
    MOOSK_NONNULL(2) MOOSK_NO_BLOCK;

/* absolute paths only; open resolves the mount, rest goes to ops.
 * out is caller-allocated (task fd table, loader, ...); 0 on success.
 * All ops-dispatching calls MAY block: backends sleep (9p waits on its
 * virtqueue via vq_xfer). */
int vfs_open(moosk::strref path, uint32_t flags, struct vfs_file *out)
    MOOSK_NONNULL(3) MOOSK_MAY_BLOCK;
int vfs_mkdir(moosk::strref path) MOOSK_MAY_BLOCK;
int vfs_unlink(moosk::strref path) MOOSK_MAY_BLOCK;
int vfs_stat(moosk::strref path, struct vfs_stat *st)
    MOOSK_NONNULL(2) MOOSK_MAY_BLOCK;

/* handle wrappers (dispatch through the file's ops) */
long vfs_read(struct vfs_file *f, void *buf, size_t len, uint64_t off)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
long vfs_write(struct vfs_file *f, const void *buf, size_t len, uint64_t off)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
long vfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap)
    MOOSK_NONNULL(1, 3) MOOSK_MAY_BLOCK;
int vfs_fstat(struct vfs_file *f, struct vfs_stat *st)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
int vfs_close(struct vfs_file *f) MOOSK_NONNULL(1) MOOSK_MAY_BLOCK;

/* join base (cwd) and name into out, normalized: '/'-rooted, '.'/'..'
 * resolved (a '..' at the root stays at the root), duplicate slashes
 * collapsed. out is replaced, not appended to. Returns the resulting
 * length, or a negative MOOSK_E*. Pure string work, never blocks. */
long vfs_path_join(moosk::string &out, moosk::strref base,
                   moosk::strref name) MOOSK_NO_BLOCK;

} /* namespace moos */

#endif /* VFS_H */
