/* kernel/fs/rust.cc — mount a file system from the Rust moos-fs crate
 * (lib/fs, nostd staticlib libmoos_fs.a; C API in the cbindgen-generated
 * fs.h) on top of a kernel block_dev (virtio-blk via drivers/virtio/vblk.cc,
 * or any other registered block device). The vfs_ops below dispatch into the
 * Rust C API; FS kind is auto-detected inside the crate (fat32 today).
 * Shell cmd: `mountfs <path> [blockdev]` (9p keeps the plain `mount`).
 *
 * The crate's C API is ptr+len throughout: no path, name or message crosses
 * the FFI boundary NUL-terminated.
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
void moos_fs_kpanic(const uint8_t *msg, size_t len) {
  moos::panic("moos-fs: %v", moosk::strarg{(const char *)msg, (unsigned)len});
}
}

namespace moos {
namespace {

hal::block_dev *g_dev;
MoosFSMount *g_mount;

uint32_t k_sector_size(void) { return g_dev->sector_size; }
uint64_t k_num_sectors(void) { return g_dev->num_sectors; }
int32_t k_read_sectors(uint64_t lba, uint8_t *buf, uint32_t nsec) {
  return hal::block_read(g_dev, lba, buf, nsec);
}
int32_t k_write_sectors(uint64_t lba, const uint8_t *buf, uint32_t nsec) {
  return hal::block_write(g_dev, lba, buf, nsec);
}
int32_t k_flush(void) { return g_dev->flush(g_dev); }

void *k_alloc(size_t size, size_t align) {
  return moosk_alloc_aligned(size, align);
}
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

/* map the crate's MOOS_FS_* codes onto moosk errnos. The three "this image
 * is unusable" conditions keep their own code and are named in the log: a
 * bare EIO tells neither the user nor a test which one happened. */
int fs_err(int32_t rc) {
  switch (rc) {
  case MOOS_FS_OK:
    return 0;
  case MOOS_FS_EIO:
    return MOOSK_EIO;
  case MOOS_FS_EBADBOOT:
    pr_err("moos-fs: bad boot sector/superblock\n");
    return MOOSK_EUCLEAN;
  case MOOS_FS_ECORRUPT:
    pr_err("moos-fs: corrupt on-disk structure\n");
    return MOOSK_EUCLEAN;
  case MOOS_FS_ESECTORSIZE:
    pr_err("moos-fs: unsupported sector size\n");
    return MOOSK_EINVAL;
  case MOOS_FS_ENOTFS:
    return MOOSK_ENODATA; /* unformatted, or no filesystem we know */
  case MOOS_FS_ENOENT:
    return MOOSK_ENOENT;
  case MOOS_FS_ERANGE:
    return MOOSK_ENAMETOOLONG; /* the crate's only ERANGE: a name that does
                                * not fit the caller's buffer */
  case MOOS_FS_ENOTDIR:
    return MOOSK_EINVAL; /* no MOOSK_ENOTDIR; EINVAL is close enough here */
  case MOOS_FS_EISDIR:
    return MOOSK_EISDIR;
  case MOOS_FS_ENOSPC:
    return MOOSK_ENOSPC;
  case MOOS_FS_EROFS:
    return MOOSK_EROFS;
  case MOOS_FS_EUNSUPPORTED:
    return MOOSK_ENOSYS;
  case MOOS_FS_EINVAL:
    return MOOSK_EINVAL;
  default:
    pr_err("moos-fs: unmapped error code %d\n", (int)rc);
    return MOOSK_EIO;
  }
}

/* vfs_mount installs the ops table only after a successful mount, so a NULL
 * mount inside them is a kernel bug, never something a user can reach */
void need_mount(void) {
  if (!g_mount)
    panic("rust-fs: op without a mounted fs\n");
}

/* the crate takes (ptr, len) for every string argument */
inline const uint8_t *bytes(moosk::strref s) {
  return (const uint8_t *)s.data();
}

extern const struct vfs_ops rfs_ops; /* defined below, used by rfs_open */

/*
 * A rust-fs node carries the resolved mount-relative path plus the
 * entry attr; open turns it into a handle id from the crate's handle
 * API (moos_fs_open), so handle I/O never re-resolves a path string
 * (unlink-while-open works through the handle). */

/* out-buffer cap for the crate's name/err strings (names truncate at 255
 * inside the crate; the buffer just has to hold one entry name) */
#define RFS_STR_CAP 256

struct rfs_node {
  moosk::string path; /* owning: the node outlives the caller's buffer */
  uint32_t attr;      /* entry attr from the lookup that resolved it */
};

struct rustfs_file {
  uint32_t handle;    /* crate handle id: the open file's real identity */
  moosk::string path; /* owning: for readdir (dirs stay path-addressed) */
  uint64_t cookie;    /* readdir position */
};

int rfs_root(struct vfs_node *out);
int rfs_lookup_at(struct vfs_node *base, moosk::strref rel,
                  struct vfs_node *out);
int rfs_open(struct vfs_node *node, uint32_t flags, struct vfs_file *out);
int rfs_release(struct vfs_node *node);

/* join a dir node's mount-relative path with a rel/leaf path into an
 * owning path for the crate (the crate treats "" and "/" as root) */
static void rfs_join(moosk::string &out, moosk::strref base,
                     moosk::strref rel) {
  if (rel.empty()) {
    out = base.empty() ? moosk::string("/") : moosk::string(base);
    return;
  }
  moosk::strref b = base.empty() ? moosk::strref("/") : base;
  vfs_path_join(out, b, rel); /* result is "/"-rooted; the crate's
                                 lookup splits on '/' and skips empties */
}

/* resolve a mount-relative path to a node via the crate's lookup */
static int rfs_lookup_path(moosk::strref path, struct vfs_node *out) {
  need_mount();
  if (path.empty())
    path = "/"; /* the mount point itself: empty relative path = root */
  char name[RFS_STR_CAP];
  MoosFSEntryInfo info;
  int rc = moos_fs_lookup(g_mount, bytes(path), path.size(), (uint8_t *)name,
                          sizeof(name), &info);
  if (rc < 0)
    return fs_err(rc);
  struct rfs_node *n = new rfs_node{moosk::string(path), info.attr};
  if (!n)
    return MOOSK_ENOMEM;
  out->ops = &rfs_ops;
  out->priv = n;
  return 0;
}

/* the mount point itself as a node: the fs root */
int rfs_root(struct vfs_node *out) { return rfs_lookup_path("/", out); }

/* resolve rel against the base node: join the node's path with rel */
int rfs_lookup_at(struct vfs_node *base, moosk::strref rel,
                  struct vfs_node *out) {
  struct rfs_node *b = (struct rfs_node *)base->priv;
  moosk::string joined;
  rfs_join(joined, b->path.ref(), rel);
  return rfs_lookup_path(joined.ref(), out);
}

int rfs_open(struct vfs_node *node, uint32_t flags, struct vfs_file *out) {
  struct rfs_node *n = (struct rfs_node *)node->priv;
  if ((flags & VFS_O_DIRECTORY) && !(n->attr & ATTR_DIRECTORY))
    return MOOSK_EINVAL; /* node not consumed: the caller releases it */

  /* open through the crate's handle API: the handle id is the open
   * file's real identity (I/O never re-resolves the path, and
   * unlink-while-open keeps working through the handle) */
  int32_t h = moos_fs_open(g_mount, bytes(n->path.ref()), n->path.size(), 0, 0);
  if (h < 0) {
    return fs_err(h); /* node not consumed */
  }
  struct rustfs_file *f = new rustfs_file{(uint32_t)h, moosk::move(n->path), 0};
  if (!f) {
    moos_fs_close(g_mount, (uint32_t)h);
    return MOOSK_ENOMEM; /* node not consumed */
  }
  delete n; /* consumed on success: the path moved into the handle */
  out->ops = &rfs_ops;
  out->priv = f;
  return 0;
}

/* create `leaf` in the resolved dir (the crate's C API is path-only, so
 * the handle path is the node's path joined with the leaf) */
int rfs_create_at(struct vfs_node *dirn, moosk::strref leaf, uint32_t flags,
                  struct vfs_file *out) {
  struct rfs_node *d = (struct rfs_node *)dirn->priv;
  moosk::string joined;
  rfs_join(joined, d->path.ref(), leaf);
  moosk::strref path = joined.ref();
  need_mount();
  /* create + open in one handle-API call */
  int32_t h = moos_fs_open(g_mount, bytes(path), path.size(), 1, ATTR_ARCHIVE);
  if (h < 0)
    return fs_err(h);
  MoosFSEntryInfo info;
  if (moos_fs_stat_handle(g_mount, (uint32_t)h, &info) != MOOS_FS_OK ||
      ((flags & VFS_O_DIRECTORY) && !(info.attr & ATTR_DIRECTORY)) ||
      (!(flags & VFS_O_DIRECTORY) && (info.attr & ATTR_DIRECTORY))) {
    moos_fs_close(g_mount, (uint32_t)h);
    return (info.attr & ATTR_DIRECTORY) ? MOOSK_EISDIR : MOOSK_EINVAL;
  }
  struct rustfs_file *f = new rustfs_file{(uint32_t)h, moosk::string(path), 0};
  if (!f) {
    moos_fs_close(g_mount, (uint32_t)h);
    return MOOSK_ENOMEM;
  }
  out->ops = &rfs_ops;
  out->priv = f;
  return 0;
}

int rfs_mkdir_at(struct vfs_node *dir, moosk::strref leaf) {
  need_mount();
  struct rfs_node *d = (struct rfs_node *)dir->priv;
  moosk::string joined;
  rfs_join(joined, d->path.ref(), leaf);
  return fs_err(moos_fs_mkdir(g_mount, bytes(joined.ref()), joined.size()));
}

/* no rmdir in the moos-fs C API yet */
int rfs_rmdir_at(struct vfs_node *, moosk::strref) { return MOOSK_ENOSYS; }

int rfs_unlink_at(struct vfs_node *dir, moosk::strref leaf) {
  need_mount();
  struct rfs_node *d = (struct rfs_node *)dir->priv;
  moosk::string joined;
  rfs_join(joined, d->path.ref(), leaf);
  int rc = fs_err(moos_fs_unlink(g_mount, bytes(joined.ref()), joined.size()));
  return rc ? rc : fs_err(moos_fs_flush(g_mount));
}

/* stat by path (shared by node stat and handle fstat — the crate's C API
 * is path-based, so fstat re-looks-up the handle's path) */
static int rfs_stat_path(moosk::strref path, struct vfs_stat *st) {
  need_mount();
  char name[RFS_STR_CAP];
  MoosFSEntryInfo info;
  int rc = moos_fs_lookup(g_mount, bytes(path), path.size(), (uint8_t *)name,
                          sizeof(name), &info);
  if (rc < 0)
    return fs_err(rc);
  st->size = info.size;
  st->mode = (info.attr & ATTR_DIRECTORY) ? VFS_S_IFDIR : VFS_S_IFREG;
  return 0;
}

int rfs_stat(struct vfs_node *node, struct vfs_stat *st) {
  struct rfs_node *n = (struct rfs_node *)node->priv;
  return rfs_stat_path(n->path.ref(), st);
}

int rfs_release(struct vfs_node *node) {
  delete (struct rfs_node *)node->priv;
  return 0;
}

long rfs_read(struct vfs_file *vf, void *buf, size_t len, uint64_t off) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  long n = moos_fs_read_handle(g_mount, f->handle, off, (uint8_t *)buf, len);
  return n < 0 ? fs_err((int32_t)n) : n;
}

long rfs_write(struct vfs_file *vf, const void *buf, size_t len, uint64_t off) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  long n =
      moos_fs_write_handle(g_mount, f->handle, off, (const uint8_t *)buf, len);
  if (n < 0)
    return fs_err((int32_t)n);
  /* the data must reach the device: a failed flush is a failed write */
  int rc = fs_err(moos_fs_flush(g_mount));
  return rc ? rc : n;
}

long rfs_readdir(struct vfs_file *vf, uint64_t *cookie, char *name,
                 size_t cap) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  MoosFSEntryInfo info;
  int rc = moos_fs_read_dir(g_mount, bytes(f->path.ref()), f->path.size(),
                            f->cookie, (uint8_t *)name, cap, &info);
  if (rc > 0)
    f->cookie++;
  *cookie = f->cookie;
  return rc < 0 ? fs_err(rc) : rc;
}

int rfs_fstat(struct vfs_file *vf, struct vfs_stat *st) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  MoosFSEntryInfo info;
  int rc = moos_fs_stat_handle(g_mount, f->handle, &info);
  if (rc != MOOS_FS_OK)
    return fs_err(rc);
  st->size = info.size;
  st->mode = (info.attr & ATTR_DIRECTORY) ? VFS_S_IFDIR : VFS_S_IFREG;
  return 0;
}

int rfs_truncate(struct vfs_file *vf, uint64_t size) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  int rc = fs_err(moos_fs_truncate_handle(g_mount, f->handle, size));
  return rc ? rc : fs_err(moos_fs_flush(g_mount));
}

int rfs_close(struct vfs_file *vf) {
  struct rustfs_file *f = (struct rustfs_file *)vf->priv;
  int rc = fs_err(moos_fs_close(g_mount, f->handle));
  delete f;
  return rc;
}

const struct vfs_ops rfs_ops = {
    .name = "rust-fs",
    .root = rfs_root,
    .lookup_at = rfs_lookup_at,
    .open = rfs_open,
    .create_at = rfs_create_at,
    .mkdir_at = rfs_mkdir_at,
    .unlink_at = rfs_unlink_at,
    .rmdir_at = rfs_rmdir_at,
    .rename_at = nullptr, /* no rename in the moos-fs C API: fallback */
    .stat = rfs_stat,
    .release = rfs_release,
    .read = rfs_read,
    .write = rfs_write,
    .readdir = rfs_readdir,
    .fstat = rfs_fstat,
    .truncate = rfs_truncate,
    .close = rfs_close,
    .dup = nullptr, /* rust-fs files are not shareable across tasks */
    /* no poll ops: regular files are always ready (the vfs default) */
    .poll = nullptr,
    .poll_arm = nullptr,
    .poll_disarm = nullptr,
};

SHELL_CMD("mountfs", "mount a block device's FS (Rust moos-fs crate) at <path>",
          [](struct console *con, int argc, const moosk::strref *argv) {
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
              if (argc > 2)
                sh_printf(con, "mountfs: no block device named '%v'\n",
                          argv[2].arg());
              else
                sh_printf(con, "mountfs: no block device registered\n");
              return -1;
            }
            g_dev = dev; /* the ops table reads g_dev during moos_fs_mount */
            char err[RFS_STR_CAP];
            size_t errlen = 0;
            MoosFSMount *m =
                moos_fs_mount(&k_fs_ops, (uint8_t *)err, sizeof(err), &errlen);
            if (!m) {
              g_dev = nullptr;
              sh_printf(con, "mountfs: %v: %v\n", dev->name.arg(),
                        moosk::strarg{err, (unsigned)errlen});
              return -1;
            }
            g_mount = m;
            int mrc = vfs_mount(argv[1], &rfs_ops);
            if (mrc) {
              moos_fs_mount_destroy(m);
              g_mount = nullptr;
              sh_printf(con, "mountfs: mount at '%v' failed: %d\n",
                        argv[1].arg(), mrc);
              return -1;
            }
            size_t vlen = 0;
            const uint8_t *ver = moos_fs_version(&vlen);
            sh_printf(con, "mountfs: %v (%v) at %v\n", dev->name.arg(),
                      moosk::strarg{(const char *)ver, (unsigned)vlen},
                      argv[1].arg());
            return 0;
          });

} /* namespace */
} /* namespace moos */
