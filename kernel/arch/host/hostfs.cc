/* hostfs — kernel-side vfs_ops over the host runner's paravirt hostfs
 * device (see hostfs.hh). Every backend op posts one hostfs_req and polls
 * the device status; the host runner executes the op synchronously on the
 * doorbell write. Only ever active in host userspace (dtb node
 * "moos,hostfs" + drivers.hostfs). */
#include <stdint.h>

#include "dtb.hh"
#include "hal.hh"
#include "hostfs.hh"
#include "moosk/alloc.hh"
#include "printk.hh"

namespace moos {

static uintptr_t g_base; /* device base from the dtb node */

/* one synchronous device transaction: post req, ring, poll status */
static void hostfs_xfer(struct hostfs_req *req) {
  hal::hal_write64(g_base + HFS_REQ, (uint64_t)(uintptr_t)req);
  hal::hal_write32(g_base + HFS_DOORBELL, 1);
  while (hal::hal_read32(g_base + HFS_STATUS) != HFS_DONE)
    hal::hal_cpu_relax();
  req->ret0 = hal::hal_read64(g_base + HFS_RET0);
  req->ret1 = hal::hal_read64(g_base + HFS_RET1);
}

static long hostfs_stat_path(moosk::strref path, uint64_t *mode_out) {
  struct hostfs_req req = {};
  req.op = HFS_OP_STAT;
  req.a0 = (uint64_t)(uintptr_t)path.data();
  req.a1 = path.size();
  hostfs_xfer(&req);
  if ((int64_t)req.ret0 < 0)
    return (long)(int64_t)req.ret0;
  *mode_out = req.ret1;
  return (long)(int64_t)req.ret0; /* size */
}

struct hostfs_node {
  moosk::string path; /* mount-relative path, owned */
};
struct hostfs_file {
  long fd;
};

static int hostfs_lookup(moosk::strref path, struct vfs_node *out) {
  uint64_t mode;
  long size = hostfs_stat_path(path, &mode);
  if (size < 0)
    return (int)size;
  struct hostfs_node *n =
      (struct hostfs_node *)calloc(1, sizeof(struct hostfs_node));
  if (!n)
    return MOOSK_ENOMEM;
  n->path = moosk::string(path);
  out->ops = &hostfs_ops;
  out->priv = n;
  return 0;
}

static int hostfs_open(struct vfs_node *n, uint32_t flags,
                       struct vfs_file *out) {
  struct hostfs_node *hn = (struct hostfs_node *)n->priv;
  struct hostfs_req req = {};
  req.op = HFS_OP_OPEN;
  req.a0 = (uint64_t)(uintptr_t)hn->path.data();
  req.a1 = hn->path.size();
  req.a2 = flags;
  hostfs_xfer(&req);
  if ((int64_t)req.ret0 < 0) {
    int rc = (int)(int64_t)req.ret0;
    free(hn);
    return rc;
  }
  struct hostfs_file *hf =
      (struct hostfs_file *)calloc(1, sizeof(struct hostfs_file));
  if (!hf) {
    struct hostfs_req cl = {};
    cl.op = HFS_OP_CLOSE;
    cl.a0 = req.ret0;
    hostfs_xfer(&cl);
    free(hn);
    return MOOSK_ENOMEM;
  }
  hf->fd = (long)(int64_t)req.ret0;
  out->ops = &hostfs_ops;
  out->priv = hf;
  free(hn); /* consumed */
  return 0;
}

static int hostfs_create(moosk::strref path, uint32_t flags,
                         struct vfs_file *out) {
  struct hostfs_req req = {};
  req.op = HFS_OP_CREATE;
  req.a0 = (uint64_t)(uintptr_t)path.data();
  req.a1 = path.size();
  req.a2 = flags;
  hostfs_xfer(&req);
  if ((int64_t)req.ret0 < 0)
    return (int)(int64_t)req.ret0;
  struct hostfs_file *hf =
      (struct hostfs_file *)calloc(1, sizeof(struct hostfs_file));
  if (!hf)
    return MOOSK_ENOMEM;
  hf->fd = (long)(int64_t)req.ret0;
  out->ops = &hostfs_ops;
  out->priv = hf;
  return 0;
}

static int hostfs_path_op(uint64_t op, moosk::strref path) {
  struct hostfs_req req = {};
  req.op = op;
  req.a0 = (uint64_t)(uintptr_t)path.data();
  req.a1 = path.size();
  hostfs_xfer(&req);
  return (int)(int64_t)req.ret0;
}

static int hostfs_mkdir(moosk::strref path) {
  return hostfs_path_op(HFS_OP_MKDIR, path);
}
static int hostfs_unlink(moosk::strref path) {
  return hostfs_path_op(HFS_OP_UNLINK, path);
}
static int hostfs_rmdir(moosk::strref path) {
  return hostfs_path_op(HFS_OP_RMDIR, path);
}

static int hostfs_stat(struct vfs_node *n, struct vfs_stat *st) {
  struct hostfs_node *hn = (struct hostfs_node *)n->priv;
  uint64_t mode;
  long size = hostfs_stat_path(hn->path.ref(), &mode);
  if (size < 0)
    return (int)size;
  st->size = (uint64_t)size;
  st->mode = (uint32_t)mode;
  return 0;
}

static int hostfs_release(struct vfs_node *n) {
  struct hostfs_node *hn = (struct hostfs_node *)n->priv;
  if (hn)
    free(hn);
  return 0;
}

static long hostfs_io(uint64_t op, struct vfs_file *f, void *buf, size_t len,
                      uint64_t off) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  struct hostfs_req req = {};
  req.op = op;
  req.a0 = (uint64_t)hf->fd;
  req.a1 = (uint64_t)(uintptr_t)buf;
  req.a2 = len;
  req.a3 = off;
  hostfs_xfer(&req);
  return (long)(int64_t)req.ret0;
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
  struct hostfs_req req = {};
  req.op = HFS_OP_READDIR;
  req.a0 = (uint64_t)hf->fd;
  req.a1 = (uint64_t)(uintptr_t)cookie;
  req.a2 = (uint64_t)(uintptr_t)name;
  req.a3 = cap;
  hostfs_xfer(&req);
  return (long)(int64_t)req.ret0;
}

static int hostfs_fstat(struct vfs_file *f, struct vfs_stat *st) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  struct hostfs_req req = {};
  req.op = HFS_OP_FSTAT;
  req.a0 = (uint64_t)hf->fd;
  hostfs_xfer(&req);
  if ((int64_t)req.ret0 < 0)
    return (int)(int64_t)req.ret0;
  st->size = req.ret0;
  st->mode = (uint32_t)req.ret1;
  return 0;
}

static int hostfs_close(struct vfs_file *f) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  if (!hf)
    return MOOSK_EBADF;
  struct hostfs_req req = {};
  req.op = HFS_OP_CLOSE;
  req.a0 = (uint64_t)hf->fd;
  hostfs_xfer(&req);
  free(hf);
  f->priv = NULL;
  return (int)(int64_t)req.ret0;
}

static int hostfs_dup(struct vfs_file *f, struct vfs_file *out) {
  struct hostfs_file *hf = (struct hostfs_file *)f->priv;
  struct hostfs_req req = {};
  req.op = HFS_OP_DUP;
  req.a0 = (uint64_t)hf->fd;
  hostfs_xfer(&req);
  if ((int64_t)req.ret0 < 0)
    return (int)(int64_t)req.ret0;
  struct hostfs_file *nf =
      (struct hostfs_file *)calloc(1, sizeof(struct hostfs_file));
  if (!nf)
    return MOOSK_ENOMEM;
  nf->fd = (long)(int64_t)req.ret0;
  out->ops = &hostfs_ops;
  out->priv = nf;
  return 0;
}

const struct vfs_ops hostfs_ops = {
    .name = "hostfs",
    .lookup = hostfs_lookup,
    .open = hostfs_open,
    .create = hostfs_create,
    .mkdir = hostfs_mkdir,
    .unlink = hostfs_unlink,
    .rmdir = hostfs_rmdir,
    .stat = hostfs_stat,
    .release = hostfs_release,
    .read = hostfs_read,
    .write = hostfs_write,
    .readdir = hostfs_readdir,
    .fstat = hostfs_fstat,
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
  if (!reg)
    return;
  g_base = (uintptr_t)dtb_prop_u64(reg, 0);
  int rc = vfs_mount("/", &hostfs_ops);
  if (rc)
    pr_err("hostfs: mount failed: %d\n", rc);
  else
    printk("mount: hostfs (host runner share)\n");
}

} /* namespace moos */
