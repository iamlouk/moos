/* hostfs — kernel-side vfs_ops over the host runner's paravirt hostfs
 * device (see hostfs.hh). Every backend op posts one hostfs_req and the
 * runner executes it synchronously on the doorbell write. Only ever active
 * in host userspace (dtb node "moos,hostfs" + drivers.hostfs).
 *
 * Node model (like tmpfs): a node carries the mount-relative path it names;
 * lookup_at joins the base node's path with the rest and stats it on the
 * host, open consumes the node into an fd handle. */
#include <stdint.h>

#include "dtb.hh"
#include "hal.hh"
#include "hostfs.hh"
#include "moosk/alloc.hh"
#include "printk.hh"

namespace moos {

static uintptr_t g_base; /* device base from the dtb node */

/* one synchronous device transaction: post the request, ring, read the
 * result. The runner executes it inside the doorbell write, so a status other
 * than HFS_DONE means the device model and this driver disagree — never
 * spin on it. */
static long hostfs_xfer(uint64_t op, uint64_t a0, uint64_t a1, uint64_t a2,
                        uint64_t a3, uint64_t *ret1) {
  struct hostfs_req req = {};
  req.op = op;
  req.a0 = a0;
  req.a1 = a1;
  req.a2 = a2;
  req.a3 = a3;
  hal::hal_write64(g_base + HFS_REQ, (uint64_t)(uintptr_t)&req);
  hal::hal_write32(g_base + HFS_DOORBELL, 1);
  if (hal::hal_read32(g_base + HFS_STATUS) != HFS_DONE)
    moos::panic("hostfs: request %llu not completed by the doorbell\n",
                (unsigned long long)op);
  if (ret1)
    *ret1 = hal::hal_read64(g_base + HFS_RET1);
  return (long)(int64_t)hal::hal_read64(g_base + HFS_RET0);
}

static long hostfs_path_op(uint64_t op, moosk::strref path) {
  return hostfs_xfer(op, (uint64_t)(uintptr_t)path.data(), path.size(), 0, 0,
                     nullptr);
}

/* stat `path`; *mode_out gets the vfs_stat mode, the size is returned */
static long hostfs_stat_path(moosk::strref path, uint32_t *mode_out) {
  uint64_t mode = 0;
  long size = hostfs_xfer(HFS_OP_STAT, (uint64_t)(uintptr_t)path.data(),
                          path.size(), 0, 0, &mode);
  if (size >= 0)
    *mode_out = (uint32_t)mode;
  return size;
}

struct hostfs_node {
  moosk::string path; /* mount-relative path of this node, owned */
};
struct hostfs_file {
  long fd;
};

/* join a node's mount-relative path with a relative rest/leaf into an owning
 * string ("" + "a/b" = "a/b", "a" + "b" = "a/b") */
static moosk::string hostfs_join(moosk::strref base, moosk::strref rel) {
  moosk::string out;
  out.push(base);
  if (!base.empty() && !rel.empty() && rel.data()[0] != '/')
    out.push('/');
  out.push(rel);
  return out;
}

static int hostfs_node_new(moosk::strref path, struct vfs_node *out) {
  struct hostfs_node *n = new hostfs_node();
  if (!n)
    return MOOSK_ENOMEM;
  n->path = moosk::string(path);
  out->ops = &hostfs_ops;
  out->priv = n;
  return 0;
}

/* the mount point itself as a node: the share root ("" mount-relative) */
static int hostfs_root(struct vfs_node *out) {
  return hostfs_node_new(moosk::strref(), out);
}

/* resolve rel against the base node: stat the joined path on the host */
static int hostfs_lookup_at(struct vfs_node *base, moosk::strref rel,
                            struct vfs_node *out) {
  struct hostfs_node *b = (struct hostfs_node *)base->priv;
  moosk::string full = hostfs_join(b->path.ref(), rel);
  uint32_t mode;
  long size = hostfs_stat_path(full.ref(), &mode);
  if (size < 0)
    return (int)size;
  return hostfs_node_new(full.ref(), out);
}

/* adopt an fd the host just opened into a file handle; on ENOMEM the fd is
 * closed again so a failed open cannot leak it */
static int hostfs_file_adopt(long fd, struct vfs_file *out) {
  struct hostfs_file *hf =
      (struct hostfs_file *)calloc(1, sizeof(struct hostfs_file));
  if (!hf) {
    hostfs_xfer(HFS_OP_CLOSE, (uint64_t)fd, 0, 0, 0, nullptr);
    return MOOSK_ENOMEM;
  }
  hf->fd = fd;
  out->ops = &hostfs_ops;
  out->priv = hf;
  return 0;
}

/* HFS_OP_OPEN/CREATE: the host returns the fd, or a negative errno */
static int hostfs_fd_op(uint64_t op, moosk::strref path, uint32_t flags,
                        struct vfs_file *out) {
  long fd =
      hostfs_xfer(op, (uint64_t)(uintptr_t)path.data(), path.size(), flags, 0,
                  nullptr);
  if (fd < 0)
    return (int)fd;
  return hostfs_file_adopt(fd, out);
}

static int hostfs_open(struct vfs_node *n, uint32_t flags,
                       struct vfs_file *out) {
  struct hostfs_node *hn = (struct hostfs_node *)n->priv;
  int rc = hostfs_fd_op(HFS_OP_OPEN, hn->path.ref(), flags, out);
  if (rc) /* the caller still owns and releases the node */
    return rc;
  delete hn; /* consumed */
  return 0;
}

/* create `leaf` in the resolved dir node: the host op takes a path */
static int hostfs_create_at(struct vfs_node *dir, moosk::strref leaf,
                            uint32_t flags, struct vfs_file *out) {
  struct hostfs_node *d = (struct hostfs_node *)dir->priv;
  moosk::string path = hostfs_join(d->path.ref(), leaf);
  return hostfs_fd_op(HFS_OP_CREATE, path.ref(), flags, out);
}

/* leaf op on a resolved parent dir node: join dir + leaf, post the op */
static int hostfs_leaf_op(uint64_t op, struct vfs_node *dir,
                          moosk::strref leaf) {
  struct hostfs_node *d = (struct hostfs_node *)dir->priv;
  moosk::string full = hostfs_join(d->path.ref(), leaf);
  return (int)hostfs_path_op(op, full.ref());
}

static int hostfs_mkdir_at(struct vfs_node *dir, moosk::strref leaf) {
  return hostfs_leaf_op(HFS_OP_MKDIR, dir, leaf);
}
static int hostfs_unlink_at(struct vfs_node *dir, moosk::strref leaf) {
  return hostfs_leaf_op(HFS_OP_UNLINK, dir, leaf);
}
static int hostfs_rmdir_at(struct vfs_node *dir, moosk::strref leaf) {
  return hostfs_leaf_op(HFS_OP_RMDIR, dir, leaf);
}

static int hostfs_rename_at(struct vfs_node *old_dir, moosk::strref old_leaf,
                            struct vfs_node *new_dir, moosk::strref new_leaf) {
  struct hostfs_node *od = (struct hostfs_node *)old_dir->priv;
  struct hostfs_node *nd = (struct hostfs_node *)new_dir->priv;
  moosk::string old_full = hostfs_join(od->path.ref(), old_leaf);
  moosk::string new_full = hostfs_join(nd->path.ref(), new_leaf);
  return (int)hostfs_xfer(HFS_OP_RENAME, (uint64_t)(uintptr_t)old_full.data(),
                          old_full.size(),
                          (uint64_t)(uintptr_t)new_full.data(),
                          new_full.size(), nullptr);
}

static int hostfs_stat(struct vfs_node *n, struct vfs_stat *st) {
  struct hostfs_node *hn = (struct hostfs_node *)n->priv;
  uint32_t mode;
  long size = hostfs_stat_path(hn->path.ref(), &mode);
  if (size < 0)
    return (int)size;
  st->size = (uint64_t)size;
  st->mode = mode;
  return 0;
}

static int hostfs_release(struct vfs_node *n) {
  delete (struct hostfs_node *)n->priv;
  return 0;
}

static long hostfs_io(uint64_t op, struct vfs_file *f, void *buf, size_t len,
                      uint64_t off) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  return hostfs_xfer(op, (uint64_t)hf->fd, (uint64_t)(uintptr_t)buf, len, off,
                     nullptr);
}

static long hostfs_read(struct vfs_file *f, void *buf, size_t len,
                        uint64_t off) {
  return hostfs_io(HFS_OP_READ, f, buf, len, off);
}
static long hostfs_write(struct vfs_file *f, const void *buf, size_t len,
                         uint64_t off) {
  return hostfs_io(HFS_OP_WRITE, f, (void *)buf, len, off);
}

static long hostfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name,
                           size_t cap) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  return hostfs_xfer(HFS_OP_READDIR, (uint64_t)hf->fd,
                     (uint64_t)(uintptr_t)cookie, (uint64_t)(uintptr_t)name,
                     cap, nullptr);
}

static int hostfs_fstat(struct vfs_file *f, struct vfs_stat *st) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  uint64_t mode = 0;
  long size = hostfs_xfer(HFS_OP_FSTAT, (uint64_t)hf->fd, 0, 0, 0, &mode);
  if (size < 0)
    return (int)size;
  st->size = (uint64_t)size;
  st->mode = (uint32_t)mode;
  return 0;
}

static int hostfs_truncate(struct vfs_file *f, uint64_t size) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  return (int)hostfs_xfer(HFS_OP_TRUNCATE, (uint64_t)hf->fd, size, 0, 0,
                          nullptr);
}

static int hostfs_close(struct vfs_file *f) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  if (!hf)
    return MOOSK_EBADF;
  long rc = hostfs_xfer(HFS_OP_CLOSE, (uint64_t)hf->fd, 0, 0, 0, nullptr);
  free(hf);
  f->priv = nullptr;
  return (int)rc;
}

static int hostfs_dup(struct vfs_file *f, struct vfs_file *out) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  long fd = hostfs_xfer(HFS_OP_DUP, (uint64_t)hf->fd, 0, 0, 0, nullptr);
  if (fd < 0)
    return (int)fd;
  int rc = hostfs_file_adopt(fd, out);
  if (!rc)
    out->access = f->access; /* the duplicate keeps the open mode */
  return rc;
}

const struct vfs_ops hostfs_ops = {
    .name = "hostfs",
    .root = hostfs_root,
    .lookup_at = hostfs_lookup_at,
    .open = hostfs_open,
    .create_at = hostfs_create_at,
    .mkdir_at = hostfs_mkdir_at,
    .unlink_at = hostfs_unlink_at,
    .rmdir_at = hostfs_rmdir_at,
    .rename_at = hostfs_rename_at,
    .stat = hostfs_stat,
    .release = hostfs_release,
    .read = hostfs_read,
    .write = hostfs_write,
    .readdir = hostfs_readdir,
    .fstat = hostfs_fstat,
    .truncate = hostfs_truncate,
    .close = hostfs_close,
    .dup = hostfs_dup,
    /* no poll ops: regular files are always ready (the vfs default) */
    .poll = nullptr,
    .poll_arm = nullptr,
    .poll_disarm = nullptr,
};

void fs_hostfs_auto_mount(const struct dtb_node *root) {
  const struct dtb_node *n = dtb_find_compatible(root, "moos,hostfs");
  if (!n)
    return; /* host userspace only; QEMU uses the virtio-9p path */
  const struct dtb_prop *reg = dtb_get_prop(n, "reg");
  if (!reg) {
    pr_err("hostfs: dtb node has no reg\n");
    return;
  }
  g_base = (uintptr_t)dtb_prop_u64(reg, 0);
  int rc = vfs_mount("/", &hostfs_ops);
  if (rc)
    pr_err("hostfs: mount failed: %d\n", rc);
  else
    printk("mount: hostfs (host runner share)\n");
}

} /* namespace moos */
