/* Minimal VFS: mount table with longest-prefix resolution, file handles
 * with per-open offset state owned by the caller (task fd table). */
#ifndef VFS_H
#define VFS_H

#include <stddef.h>
#include <stdint.h>

#include "moosk/attrs.hh"
namespace moos {

#define VFS_NOFILE 8
#define VFS_PATH 256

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
  const char *name;
  /* path is relative to the mount point, no leading '/' */
  int (*open)(const char *path, uint32_t flags, struct vfs_file *out);
  int (*mkdir)(const char *path);
  int (*unlink)(const char *path);
  int (*stat)(const char *path, struct vfs_stat *st);
  /* len < 0 on error; read/write at absolute offset off */
  long (*read)(struct vfs_file *f, void *buf, size_t len, uint64_t off);
  long (*write)(struct vfs_file *f, const void *buf, size_t len, uint64_t off);
  /* iterate: returns 1 name, 0 = end, <0 error; *cookie in/out */
  int (*readdir)(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap);
  int (*fstat)(struct vfs_file *f, struct vfs_stat *st);
  int (*close)(struct vfs_file *f);
};

/* register ops at abs path (e.g. "/"); longest prefix wins. Pure table
 * write, no backend I/O, never blocks. */
int vfs_mount(const char *path, const struct vfs_ops *ops) MOOSK_NONNULL(1, 2)
    MOOSK_NO_BLOCK;

/* absolute paths only; open resolves the mount, rest goes to ops.
 * out is caller-allocated (task fd table, loader, ...); 0 on success.
 * All ops-dispatching calls MAY block: backends sleep (9p waits on its
 * virtqueue via vq_xfer). */
int vfs_open(const char *path, uint32_t flags, struct vfs_file *out)
    MOOSK_NONNULL(1, 3) MOOSK_MAY_BLOCK;
int vfs_mkdir(const char *path) MOOSK_NONNULL(1) MOOSK_MAY_BLOCK;
int vfs_unlink(const char *path) MOOSK_NONNULL(1) MOOSK_MAY_BLOCK;
int vfs_stat(const char *path, struct vfs_stat *st) MOOSK_NONNULL(1, 2)
    MOOSK_MAY_BLOCK;

/* handle wrappers (dispatch through the file's ops) */
long vfs_read(struct vfs_file *f, void *buf, size_t len, uint64_t off)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
long vfs_write(struct vfs_file *f, const void *buf, size_t len, uint64_t off)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
int vfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap)
    MOOSK_NONNULL(1, 2, 3) MOOSK_MAY_BLOCK;
int vfs_fstat(struct vfs_file *f, struct vfs_stat *st) MOOSK_NONNULL(1, 2)
    MOOSK_MAY_BLOCK;
int vfs_close(struct vfs_file *f) MOOSK_NONNULL(1) MOOSK_MAY_BLOCK;

/* join base (cwd) and name into out; absolute name wins; 0 on success.
 * Pure string work, never blocks. */
int vfs_path_join(char *out, size_t cap, const char *base, const char *name)
    MOOSK_NONNULL(1, 3, 4) MOOSK_NO_BLOCK;

} /* namespace moos */

#endif /* VFS_H */
