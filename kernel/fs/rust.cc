/* kernel/fs/rust.cc — mount a file system from the Rust moos-fs crate
 * (lib/fs, nostd staticlib libmoos_fs.a; C API in the cbindgen-generated
 * fs.h) on top of a kernel block_dev (virtio-blk via drivers/virtio/vblk.cc,
 * or any other registered block device). The vfs_ops below dispatch into the
 * Rust C API; FS kind is auto-detected inside the crate (fat32 today).
 * Shell cmd: `mountfs <path> [blockdev]` (9p keeps the plain `mount`).
 */
#include "fs.h"

#include "../drivers/block/block.hh"
#include "../console.hh"
#include "../hal.hh"
#include "moosk/alloc.hh"
#include "moosk/moosk.hh"
#include "../printk.hh"
#include "../shell.hh"
#include "../vfs.hh"

/* extern "C" shims the Rust staticlib calls for allocation + panics (used
 * before the mount ops are installed and by the panic handler) */
extern "C" {
void *moos_fs_kmalloc(size_t size, size_t align) {
  return moosk_alloc_aligned(size, align);
}
void moos_fs_kfree(void *p) { free(p); }
void moos_fs_kpanic(const char *msg) { moos::panic("moos-fs: %s", msg); }
}

namespace moos {
namespace {

/* ---- block-device ops table (MoosFSBlockOps) over a block_dev ---- */

hal::block_dev *g_dev;
MoosFSMount *g_mount;

uint32_t k_sector_size(void) { return g_dev->sector_size; }
uint64_t k_num_sectors(void) { return g_dev->num_sectors; }
int32_t k_read_sectors(uint64_t lba, uint8_t *buf, uint32_t nsec) {
  return g_dev->read_sectors(g_dev, lba, buf, nsec);
}
int32_t k_write_sectors(uint64_t lba, const uint8_t *buf, uint32_t nsec) {
  return g_dev->write_sectors(g_dev, lba, buf, nsec);
}
int32_t k_flush(void) { return g_dev->flush(g_dev); }

void *k_alloc(size_t size, size_t align) { return moosk_alloc_aligned(size, align); }
void k_dealloc(void *p, size_t, size_t) { free(p); }

const MoosFSMountOps k_fs_ops = {
    .version = MOOS_FS_OPS_VERSION,
    .alloc = k_alloc,
    .dealloc = k_dealloc,
    .block =
        {
            .version = MOOS_FS_OPS_VERSION,
            .sector_size = k_sector_size,
            .num_sectors = k_num_sectors,
            .read_sectors = k_read_sectors,
            .write_sectors = k_write_sectors,
            .flush = k_flush,
        },
};

/* map the crate's MOOS_FS_* codes onto moosk errnos */
int fs_err(int32_t rc) {
  switch (rc) {
  case MOOS_FS_OK:
    return 0;
  case MOOS_FS_EIO:
    return MOOSK_EIO;
  case MOOS_FS_ENOENT:
    return MOOSK_ENOENT;
  case MOOS_FS_ENOTDIR:
    return MOOSK_EINVAL; /* no MOOSK_ENOTDIR; EINVAL is close enough here */
  case MOOS_FS_EISDIR:
    return MOOSK_EISDIR;
  case MOOS_FS_ENOSPC:
    return MOOSK_ENOSPC;
  default:
    return MOOSK_EIO;
  }
}

extern const struct vfs_ops rfs_ops; /* defined below, used by rfs_open */

/* ---- per-open vfs state: the path (the FS API is path-based) ---- */

struct rustfs_file {
  char path[VFS_PATH];
  uint64_t cookie; /* readdir position */
};

int rfs_open(const char *path, uint32_t flags, struct vfs_file *out) {
  if (!g_mount)
    return MOOSK_ENOENT;
  if (!path[0])
    path = "/"; /* the mount point itself: empty relative path = root */
  if (flags & VFS_O_CREAT) {
    int rc = moos_fs_create(g_mount, path, 0x20);
    if (rc != MOOS_FS_OK)
      return fs_err(rc);
  }
  char name[256];
  MoosFSEntryInfo info;
  int rc = moos_fs_lookup(g_mount, path, name, sizeof(name), &info);
  if (rc != MOOS_FS_OK)
    return fs_err(rc);
  if ((flags & VFS_O_DIRECTORY) && !(info.attr & 0x10))
    return MOOSK_EINVAL;

  struct rustfs_file *f = (struct rustfs_file *)calloc(1, sizeof(*f));
  if (!f)
    return MOOSK_ENOMEM;
  size_t n = strnlen(path, sizeof(f->path) - 1);
  memcpy(f->path, path, n);
  f->path[n] = 0;
  out->ops = &rfs_ops;
  out->priv = f;
  return 0;
}

int rfs_mkdir(const char *path) {
  if (!g_mount)
    return MOOSK_ENOENT;
  return fs_err(moos_fs_mkdir(g_mount, path));
}

int rfs_unlink(const char *path) {
  if (!g_mount)
    return MOOSK_ENOENT;
  int rc = fs_err(moos_fs_unlink(g_mount, path));
  if (rc == 0)
    fs_err(moos_fs_flush(g_mount));
  return rc;
}

int rfs_stat(const char *path, struct vfs_stat *st) {
  if (!g_mount)
    return MOOSK_ENOENT;
  if (!path[0])
    path = "/";
  char name[256];
  MoosFSEntryInfo info;
  int rc = moos_fs_lookup(g_mount, path, name, sizeof(name), &info);
  if (rc != MOOS_FS_OK)
    return fs_err(rc);
  st->size = info.size;
  st->mode = (info.attr & 0x10) ? VFS_S_IFDIR : 0100000;
  return 0;
}

long rfs_read(struct vfs_file *vf, void *buf, size_t len, uint64_t off) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  long n = moos_fs_read(g_mount, f->path, off, (uint8_t *)buf, len);
  return n < 0 ? fs_err((int32_t)n) : n;
}

long rfs_write(struct vfs_file *vf, const void *buf, size_t len, uint64_t off) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  long n = moos_fs_write(g_mount, f->path, off, (const uint8_t *)buf, len);
  if (n >= 0)
    moos_fs_flush(g_mount); /* persist to the block device */
  return n < 0 ? fs_err((int32_t)n) : n;
}

int rfs_readdir(struct vfs_file *vf, uint64_t *cookie, char *name, size_t cap) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  MoosFSEntryInfo info;
  int rc = moos_fs_read_dir(g_mount, f->path, f->cookie, name, cap, &info);
  if (rc > 0)
    f->cookie++;
  *cookie = f->cookie;
  return rc < 0 ? fs_err(rc) : rc;
}

int rfs_fstat(struct vfs_file *vf, struct vfs_stat *st) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  return rfs_stat(f->path, st);
}

int rfs_close(struct vfs_file *vf) {
  free(vf->priv);
  return 0;
}

const struct vfs_ops rfs_ops = {
    .name = "rust-fs",
    .open = rfs_open,
    .mkdir = rfs_mkdir,
    .unlink = rfs_unlink,
    .stat = rfs_stat,
    .read = rfs_read,
    .write = rfs_write,
    .readdir = rfs_readdir,
    .fstat = rfs_fstat,
    .close = rfs_close,
};

/* ---- mount shell cmd ---- */

int cmd_mountfs(struct console *con, int argc, const char *const *argv) {
  if (argc < 2) {
    sh_printf(con, "usage: mountfs <path> [blockdev]\n");
    return -1;
  }
  if (g_mount) {
    sh_printf(con, "mountfs: already mounted\n");
    return -1;
  }
  hal::block_dev *dev =
      argc > 2 ? hal::block_find(argv[2]) : hal::block_first();
  if (!dev) {
    sh_printf(con, "mountfs: no block device%s\n", argc > 2 ? "" : " (pass one)");
    return -1;
  }
  g_dev = dev; /* the ops table reads g_dev during moos_fs_mount */
  char err[256] = {0};
  MoosFSMount *m = moos_fs_mount(&k_fs_ops, err, sizeof(err));
  if (!m) {
    g_dev = nullptr;
    sh_printf(con, "mountfs: %s: %s\n", dev->name, err);
    return -1;
  }
  g_mount = m;
  if (vfs_mount(argv[1], &rfs_ops)) {
    moos_fs_mount_destroy(m);
    g_mount = nullptr;
    sh_printf(con, "mountfs: vfs_mount %s failed\n", argv[1]);
    return -1;
  }
  sh_printf(con, "mountfs: %s (%s) at %s\n", dev->name, moos_fs_version(), argv[1]);
  return 0;
}
SHELL_CMD("mountfs", "mount a block device's FS (Rust moos-fs crate) at <path>", cmd_mountfs);

} /* namespace */
} /* namespace moos */
