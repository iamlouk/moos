/* Minimal VFS: mount table (longest-prefix) + node-based resolution —
 * the mount table picks the fs, its root node IS the mount point, and
 * lookup_at walks the rest of the path from that node; vfs_lookup
 * resolves a path to a vfs_node, open consumes it into the handle.
 * See vfs.hh. */
#include <stdint.h>

#include "config.hh"      /* cfg::fs_max_mounts */
#include "moosk/alloc.hh" /* malloc/free (rename fallback) */
#include "moosk/moosk.hh"
#include "moosk/syscall.hh" /* MOOSK_POLL* event bits */
#include "printk.hh"
#include "sched.hh" /* sched_lock */
#include "util.hh"
#include "vfs.hh"
namespace moos {

static constexpr unsigned NMOUNTS = cfg::fs_max_mounts;

struct mount {
  /* owning, no length cap. Zero-initialized static storage is a valid
   * empty moosk::string (SSO, len 0), so the table needs no ctor run. */
  moosk::string path;
  const struct vfs_ops *ops;
};

static struct mount mounts[NMOUNTS];
static unsigned nmounts;

int vfs_mount(moosk::strref path, const struct vfs_ops *ops) {
  if (nmounts >= NMOUNTS)
    return MOOSK_ENOMEM;
  /* a mount without an ops table (or the ops the resolution walk needs)
   * would be a NULL call later: reject it at mount time by name */
  if (!ops || !ops->root || !ops->lookup_at || !ops->open || !ops->release)
    return MOOSK_EINVAL;
  /* validate BEFORE claiming the slot: a failed mount must not leave an
   * empty entry that find_mount matches against every path */
  if (path.empty() || path[0] != '/')
    return MOOSK_EINVAL;
  struct mount *m = &mounts[nmounts++];
  m->path = path;
  m->ops = ops;
  return 0;
}

/* longest mount prefix of path; *rest is the remainder with leading
 * slashes stripped */
static struct mount *find_mount(moosk::strref path, moosk::strref *rest) {
  struct mount *best = NULL;
  for (unsigned i = 0; i < nmounts; i++) {
    struct mount *m = &mounts[i];
    unsigned mlen = m->path.size();
    if (mlen > path.size())
      continue;
    if (!path.starts_with(m->path.ref()))
      continue;
    /* deeper mounts must end at a component boundary; "/" (len 1)
     * matches every absolute path */
    if (mlen > 1 && mlen < path.size() && path[mlen] != '/')
      continue;
    if (!best || mlen > best->path.size())
      best = m;
  }
  if (!best)
    return NULL;
  unsigned off = best->path.size();
  while (off < path.size() && path[off] == '/')
    off++;
  *rest = path.slice(off);
  return best;
}

/* resolve the mount + backend node for an absolute path: longest-prefix
 * mount, then lookup_at from its root; a path landing exactly on the
 * mount point resolves to the root node itself. */
static int lookup_node(moosk::strref path, struct mount **m_out,
                       struct vfs_node *n) {
  moosk::strref rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  if (rest.empty()) { /* the mount point itself: the root node IS it */
    int rc = m->ops->root(n);
    if (rc)
      return rc;
    *m_out = m;
    return 0;
  }
  struct vfs_node root;
  int rc = m->ops->root(&root);
  if (rc)
    return rc;
  rc = m->ops->lookup_at(&root, rest, n);
  m->ops->release(&root);
  if (rc)
    return rc;
  *m_out = m;
  return 0;
}

int vfs_lookup(moosk::strref path, struct vfs_node *out) {
  struct mount *m;
  return lookup_node(path, &m, out);
}

int vfs_node_release(struct vfs_node *n) {
  if (!n || !n->ops)
    return MOOSK_EBADF;
  return n->ops->release(n);
}

int vfs_node_stat(struct vfs_node *n, struct vfs_stat *st) {
  if (!n || !n->ops)
    return MOOSK_EBADF;
  return n->ops->stat(n, st);
}

/* every open flag we implement: an unknown one must fail the open, since
 * silently ignoring it (e.g. O_TRUNC) changes what the caller asked for */
#define VFS_O_ALL (VFS_O_ACCMODE | VFS_O_CREAT | VFS_O_DIRECTORY)

int vfs_open(moosk::strref path, uint32_t flags, struct vfs_file *out) {
  /* 3 is not an access mode: reject it instead of guessing RDWR */
  if ((flags & VFS_O_ACCMODE) == VFS_O_ACCMODE || (flags & ~VFS_O_ALL))
    return MOOSK_EINVAL;
  moosk::strref rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  memset(out, 0, sizeof(*out));
  int rc;
  if (flags & VFS_O_CREAT) { /* creation splits parent/leaf in the backend */
    if (!m->ops->create)
      return MOOSK_ENOSYS;
    rc = m->ops->create(rest, flags, out);
  } else {
    /* resolve to a node first; the fd holds the node via the handle's priv */
    struct vfs_node n;
    rc = lookup_node(path, &m, &n);
    if (rc)
      return rc;
    rc = m->ops->open(&n, flags, out);
    if (rc) /* open failed: the node is still ours to release */
      m->ops->release(&n);
  }
  if (!rc)
    out->access =
        flags & VFS_O_ACCMODE; /* the mode every op is checked against */
  return rc;
}

/* split an absolute path into (parent absolute path, leaf) at the last
 * '/'. The parent of "/x" is "/"; a trailing '/' (empty leaf) is EINVAL. */
static int split_leaf(moosk::strref path, moosk::strref *parent,
                      moosk::strref *leaf) {
  unsigned slash = path.size();
  for (unsigned i = path.size(); i > 0; i--)
    if (path[i - 1] == '/') {
      slash = i - 1;
      break;
    }
  if (slash + 1 == path.size())
    return MOOSK_EINVAL; /* trailing '/' */
  *parent = slash == 0 ? moosk::strref("/") : path.slice(0, slash);
  *leaf = path.slice(slash + 1);
  return 0;
}

/* run a leaf op (mkdir_at/unlink_at/rmdir_at) on a path: resolve the
 * parent to a dir node, dispatch the leaf to it, release the node */
static int leaf_op(moosk::strref path,
                   int (*op)(struct vfs_node *, moosk::strref)) {
  moosk::strref parent, leaf;
  int rc = split_leaf(path, &parent, &leaf);
  if (rc)
    return rc;
  struct vfs_node dir;
  rc = vfs_lookup(parent, &dir);
  if (rc)
    return rc;
  if (!op) {
    vfs_node_release(&dir);
    return MOOSK_ENOSYS;
  }
  rc = op(&dir, leaf);
  vfs_node_release(&dir);
  return rc;
}

int vfs_mkdir(moosk::strref path) {
  moosk::strref rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  return leaf_op(path, m->ops->mkdir_at);
}

int vfs_unlink(moosk::strref path) {
  moosk::strref rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  return leaf_op(path, m->ops->unlink_at);
}

int vfs_rmdir(moosk::strref path) {
  moosk::strref rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  return leaf_op(path, m->ops->rmdir_at);
}

/* rename fallback for backends without rename_at (or cross-mount):
 * streamed copy + unlink, same semantics as before. Not atomic. */
#define VFS_RENAME_CHUNK cfg::fs_rename_chunk
static int vfs_rename_fallback(moosk::strref oldp, moosk::strref newp) {
  struct vfs_stat st;
  int rc = vfs_stat(oldp, &st);
  if (rc)
    return rc;
  if ((st.mode & VFS_S_IFMT) == VFS_S_IFDIR)
    return MOOSK_ENOSYS; /* dirs: no rename without a backend op */
  struct vfs_stat st2;
  if (vfs_stat(newp, &st2) == 0) {
    if ((st2.mode & VFS_S_IFMT) == VFS_S_IFDIR)
      return MOOSK_EISDIR;
    rc = vfs_unlink(newp); /* TRUNC semantics: replace the dest */
    if (rc)
      return rc;
  }
  struct vfs_file in, out;
  rc = vfs_open(oldp, VFS_O_RDONLY, &in);
  if (rc)
    return rc;
  rc = vfs_open(newp, VFS_O_WRONLY | VFS_O_CREAT, &out);
  if (rc) {
    vfs_close(&in);
    return rc;
  }
  uint8_t *buf = (uint8_t *)malloc(VFS_RENAME_CHUNK);
  if (!buf) {
    vfs_close(&in);
    vfs_close(&out);
    return MOOSK_ENOMEM;
  }
  uint64_t off = 0;
  long r;
  while ((r = vfs_read(&in, buf, VFS_RENAME_CHUNK, off)) > 0) {
    long w = vfs_write(&out, buf, (size_t)r, off);
    if (w != r) {
      rc = w < 0 ? (int)w : MOOSK_EIO;
      goto out;
    }
    off += (uint64_t)r;
  }
  if (r < 0)
    rc = (int)r;
out:
  free(buf);
  vfs_close(&in);
  int rc2 = vfs_close(&out);
  if (!rc)
    rc = rc2;
  if (!rc)
    rc = vfs_unlink(oldp);
  return rc;
#undef VFS_RENAME_CHUNK
}

int vfs_rename(moosk::strref oldp, moosk::strref newp) {
  if (oldp == newp)
    return 0; /* rename(x, x) is a no-op */
  moosk::strref old_parent, old_leaf, new_parent, new_leaf;
  int rc = split_leaf(oldp, &old_parent, &old_leaf);
  if (rc)
    return rc;
  rc = split_leaf(newp, &new_parent, &new_leaf);
  if (rc)
    return rc;
  struct vfs_node old_dir, new_dir;
  rc = vfs_lookup(old_parent, &old_dir);
  if (rc)
    return rc;
  rc = vfs_lookup(new_parent, &new_dir);
  if (rc) {
    vfs_node_release(&old_dir);
    return rc;
  }
  if (old_dir.ops == new_dir.ops && new_dir.ops->rename_at)
    rc = old_dir.ops->rename_at(&old_dir, old_leaf, &new_dir, new_leaf);
  else
    rc = vfs_rename_fallback(oldp, newp); /* no op or cross-mount */
  vfs_node_release(&old_dir);
  vfs_node_release(&new_dir);
  return rc;
}

int vfs_stat(moosk::strref path, struct vfs_stat *st) {
  struct mount *m;
  struct vfs_node n;
  int rc = lookup_node(path, &m, &n);
  if (rc)
    return rc;
  rc = m->ops->stat(&n, st);
  m->ops->release(&n);
  return rc;
}

/* a handle's open mode decides whether an op may touch it at all;
 * VFS_O_RDONLY is 0, so a zero-initialized handle reads as read-only */
static bool acc_readable(const struct vfs_file *f) {
  return f->access != VFS_O_WRONLY;
}

static bool acc_writable(const struct vfs_file *f) {
  return f->access == VFS_O_WRONLY || f->access == VFS_O_RDWR;
}

/* every handle comes from vfs_open/create or a backend constructor, so an
 * unset ops table or op is a kernel bug, not something a user can cause */
static const struct vfs_ops *file_ops(const struct vfs_file *f,
                                      const char *what) {
  if (!f->ops)
    panic("vfs: %s on an uninitialised vfs_file (no ops)\n", what);
  return f->ops;
}

static void need_op(bool present, const struct vfs_ops *o, const char *what) {
  if (!present)
    panic("vfs: '%v' has no %s op\n", o->name.arg(), what);
}

long vfs_read(struct vfs_file *f, void *buf, size_t len, uint64_t off) {
  const struct vfs_ops *o = file_ops(f, "read");
  need_op(o->read != nullptr, o, "read");
  if (!acc_readable(f))
    return MOOSK_EBADF;
  return o->read(f, buf, len, off);
}

long vfs_write(struct vfs_file *f, const void *buf, size_t len, uint64_t off) {
  const struct vfs_ops *o = file_ops(f, "write");
  need_op(o->write != nullptr, o, "write");
  if (!acc_writable(f))
    return MOOSK_EBADF;
  return o->write(f, buf, len, off);
}

long vfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap) {
  const struct vfs_ops *o = file_ops(f, "readdir");
  need_op(o->readdir != nullptr, o, "readdir");
  if (!acc_readable(f))
    return MOOSK_EBADF;
  return o->readdir(f, cookie, name, cap);
}

int vfs_fstat(struct vfs_file *f, struct vfs_stat *st) {
  const struct vfs_ops *o = file_ops(f, "fstat");
  need_op(o->fstat != nullptr, o, "fstat");
  return o->fstat(f, st);
}

int vfs_ftruncate(struct vfs_file *f, uint64_t size) {
  if (!f || !f->ops)
    return MOOSK_EBADF;
  if (!f->ops->truncate)
    return MOOSK_ENOSYS;
  /* one type check for every backend: a directory is EISDIR everywhere,
   * instead of whatever the backend's own truncate would report */
  struct vfs_stat st;
  if (vfs_fstat(f, &st) == 0 && (st.mode & VFS_S_IFMT) == VFS_S_IFDIR)
    return MOOSK_EISDIR;
  if (!acc_writable(f))
    return MOOSK_EINVAL; /* POSIX ftruncate: "not open for writing" */
  return f->ops->truncate(f, size);
}

int vfs_truncate(moosk::strref path, uint64_t size) {
  struct vfs_file f;
  int rc = vfs_open(path, VFS_O_WRONLY, &f);
  if (rc)
    return rc;
  rc = vfs_ftruncate(&f, size);
  int rc2 = vfs_close(&f);
  return rc ? rc : rc2;
}

int vfs_close(struct vfs_file *f) {
  if (!f || !f->ops)
    return MOOSK_EBADF;
  need_op(f->ops->close != nullptr, f->ops, "close");
  int rc = f->ops->close(f);
  f->ops = nullptr; /* a closed handle must not be used again */
  return rc;
}

/* default poll for backends without a poll op: regular files and the
 * like are always readable/writable */
unsigned vfs_poll(struct vfs_file *f, unsigned events) {
  const struct vfs_ops *o = file_ops(f, "poll");
  if (!o->poll)
    return events & (MOOSK_POLLIN | MOOSK_POLLOUT);
  return o->poll(f, events);
}

void vfs_poll_arm(struct vfs_file *f, struct vfs_poll_link *l) {
  const struct vfs_ops *o = file_ops(f, "poll_arm");
  if (o->poll_arm)
    o->poll_arm(f, l);
}

void vfs_poll_disarm(struct vfs_file *f, struct vfs_poll_link *l) {
  const struct vfs_ops *o = file_ops(f, "poll_disarm");
  if (o->poll_disarm)
    o->poll_disarm(f, l);
}

/* shared poller-list ops for backends that keep a `vfs_poll_link *` head
 * (pipe, console): both take sched_lock, matching the waitq discipline */
void vfs_poll_link_push(struct vfs_poll_link **head, struct vfs_poll_link *l) {
  moosk::guard<moosk::spinlock> g(&sched_lock);
  l->next = *head;
  *head = l;
}

void vfs_poll_link_remove(struct vfs_poll_link **head,
                          struct vfs_poll_link *l) {
  moosk::guard<moosk::spinlock> g(&sched_lock);
  struct vfs_poll_link **pp = head;
  while (*pp && *pp != l)
    pp = &(*pp)->next;
  if (*pp)
    *pp = l->next;
  l->next = NULL;
}

/* impl of the vfs.hh contract: out is rebuilt from scratch, no cap */
long vfs_path_join(moosk::string &out, moosk::strref base, moosk::strref name) {
  if (name.empty())
    return MOOSK_EINVAL;

  moosk::buf<unsigned> starts; /* offset of each written segment */
  out.clear();
  out.push('/');

  /* relative names resolve their segments against base's */
  moosk::strref parts[2];
  int nparts;
  if (name[0] == '/') {
    parts[0] = name;
    nparts = 1;
  } else {
    if (base.empty())
      return MOOSK_EINVAL;
    parts[0] = base;
    parts[1] = name;
    nparts = 2;
  }

  for (int i = 0; i < nparts; i++) {
    moosk::strref p = parts[i];
    while (!p.empty()) {
      while (!p.empty() && p[0] == '/')
        p = p.slice(1);
      unsigned seg_len = p.find('/');
      moosk::strref seg = p.slice(0, seg_len);
      p = p.slice(seg_len);
      if (seg.empty())
        break;
      if (seg.size() == 1 && seg[0] == '.')
        continue;
      if (seg.size() == 2 && seg[0] == '.' && seg[1] == '.') {
        if (starts.length)
          out.truncate(starts.pointer[--starts.length]); /* pop */
        continue;
      }
      starts.push(out.size());
      if (out.size() > 1) /* no separator right after the root '/' */
        out.push('/');
      out.push(seg);
    }
  }
  return (long)out.size();
}
} /* namespace moos */
