/* tmpfs: in-memory VFS backend. A tree of nodes under one global root;
 * file payload is a growable moosk::buf<char>. All ops take tmpfs_lock
 * (a sleep_lock): VFS calls can interleave on different harts when a
 * 9p op sleeps and drops the BKL, so the tree needs a real lock, not
 * just the BKL. One instance, shared by every tmpfs mount point. */
#include <stdint.h>

#include "fs/tmpfs.hh"
#include "moosk/moosk.hh"
#include "sched.hh" /* sleep_lock */
#include "vfs.hh"
namespace moos {

struct tnode {
  moosk::string name;
  bool is_dir = false;
  moosk::buf<char> data;           /* file payload */
  moosk::buf<struct tnode *> kids; /* dir children (owned) */
};

static struct tnode *root; /* allocated by the first mount */
static sleep_lock tmpfs_lock("tmpfs");

static int tmpfs_lookup(moosk::strref path, struct vfs_node *out);
static int tmpfs_open(struct vfs_node *n, uint32_t flags, struct vfs_file *out);
static int tmpfs_create(moosk::strref path, uint32_t flags,
                        struct vfs_file *out);
static int tmpfs_mkdir(moosk::strref path);
static int tmpfs_unlink(moosk::strref path);
static int tmpfs_rmdir(moosk::strref path);
static int tmpfs_stat(struct vfs_node *n, struct vfs_stat *st);
static int tmpfs_release(struct vfs_node *n);
static long tmpfs_read(struct vfs_file *f, void *buf, size_t len, uint64_t off);
static long tmpfs_write(struct vfs_file *f, const void *buf, size_t len,
                        uint64_t off);
static long tmpfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name,
                          size_t cap);
static int tmpfs_fstat(struct vfs_file *f, struct vfs_stat *st);
static int tmpfs_close(struct vfs_file *f);

static const struct vfs_ops tmpfs_ops = {
    "tmpfs",       tmpfs_lookup, tmpfs_open,    tmpfs_create, tmpfs_mkdir,
    tmpfs_unlink,  tmpfs_rmdir,  tmpfs_stat,    tmpfs_release, tmpfs_read,
    tmpfs_write,  tmpfs_readdir, tmpfs_fstat, tmpfs_close,  nullptr, /* dup:
                   tmpfs files are not shareable across tasks */
};

/* find child `name` in dir; returns the index via idx_out (or -1) */
static struct tnode *find_kid(struct tnode *dir, moosk::strref name,
                              unsigned *idx_out) {
  for (unsigned i = 0; i < dir->kids.size(); i++)
    if (dir->kids[i]->name.ref() == name) {
      if (idx_out)
        *idx_out = i;
      return dir->kids[i];
    }
  return NULL;
}

/* resolve a mount-relative path ("a/b/c") to a node, or NULL */
static struct tnode *resolve(moosk::strref path) {
  struct tnode *cur = root;
  unsigned off = 0;
  while (off < path.size()) {
    unsigned slash = off;
    while (slash < path.size() && path[slash] != '/')
      slash++;
    if (slash > off && cur->is_dir) {
      struct tnode *kid = find_kid(cur, path.slice(off, slash), NULL);
      if (!kid)
        return NULL;
      cur = kid;
    }
    off = slash + 1;
  }
  return cur;
}

/* resolve the parent dir of path; *leaf gets the last component. A
 * single-component path's parent is the mount root (resolve("") = root) */
static struct tnode *resolve_parent(moosk::strref path, moosk::strref *leaf) {
  unsigned last = path.size();
  while (last > 0 && path[last - 1] != '/')
    last--;
  struct tnode *dir =
      resolve(last > 0 ? path.slice(0, last - 1) : moosk::strref());
  if (!dir || !dir->is_dir)
    return NULL;
  *leaf = path.slice(last);
  return dir;
}

static struct tnode *node_new(moosk::strref name, bool is_dir) {
  struct tnode *n = new tnode();
  if (!n)
    return NULL;
  n->name = name;
  n->is_dir = is_dir;
  return n;
}

static void node_free(struct tnode *n) {
  for (unsigned i = 0; i < n->kids.size(); i++)
    node_free(n->kids[i]);
  delete n;
}

/* resolve a mount-relative path to its node (the tmpfs node IS the vfs
 * node priv) */
static int tmpfs_lookup(moosk::strref path, struct vfs_node *out) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *n = resolve(path);
  if (!n)
    return MOOSK_ENOENT;
  out->ops = &tmpfs_ops;
  out->priv = n;
  return 0;
}

/* open a resolved node; the handle holds the node itself */
static int tmpfs_open(struct vfs_node *node, uint32_t flags,
                      struct vfs_file *out) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *n = (struct tnode *)node->priv;
  if ((flags & VFS_O_DIRECTORY) && !n->is_dir)
    return MOOSK_EINVAL; /* no ENOTDIR in the moosk errno set */
  if (!(flags & VFS_O_DIRECTORY) && n->is_dir)
    return MOOSK_EISDIR;
  out->ops = &tmpfs_ops;
  out->priv = n; /* consumes the node */
  return 0;
}

static int tmpfs_create(moosk::strref path, uint32_t flags,
                        struct vfs_file *out) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *n = resolve(path);
  if (!n) {
    moosk::strref leaf;
    struct tnode *dir = resolve_parent(path, &leaf);
    if (!dir || leaf.empty())
      return MOOSK_ENOENT;
    if (find_kid(dir, leaf, NULL))
      return MOOSK_EEXIST; /* O_CREAT on a dir is not supported */
    n = node_new(leaf, false);
    if (!n)
      return MOOSK_ENOMEM;
    dir->kids.push(n);
  }
  if ((flags & VFS_O_DIRECTORY) && !n->is_dir)
    return MOOSK_EINVAL; /* no ENOTDIR in the moosk errno set */
  if (!(flags & VFS_O_DIRECTORY) && n->is_dir)
    return MOOSK_EISDIR;
  out->ops = &tmpfs_ops;
  out->priv = n;
  return 0;
}

static int tmpfs_mkdir(moosk::strref path) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  moosk::strref leaf;
  struct tnode *dir = resolve_parent(path, &leaf);
  if (!dir || leaf.empty())
    return MOOSK_ENOENT;
  if (find_kid(dir, leaf, NULL))
    return MOOSK_EEXIST;
  struct tnode *n = node_new(leaf, true);
  if (!n)
    return MOOSK_ENOMEM;
  dir->kids.push(n);
  return 0;
}

static int tmpfs_unlink(moosk::strref path) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  moosk::strref leaf;
  struct tnode *dir = resolve_parent(path, &leaf);
  if (!dir || leaf.empty())
    return MOOSK_ENOENT;
  unsigned idx;
  struct tnode *n = find_kid(dir, leaf, &idx);
  if (!n)
    return MOOSK_ENOENT;
  if (n->is_dir)
    return n->kids.size() ? MOOSK_ENOTEMPTY : MOOSK_EISDIR;
  /* shift the kids table down over the removed slot */
  for (unsigned i = idx; i + 1 < dir->kids.size(); i++)
    dir->kids[i] = dir->kids[i + 1];
  dir->kids.length--;
  node_free(n);
  return 0;
}

/* rmdir: only an empty directory (unlink stays file-only) */
static int tmpfs_rmdir(moosk::strref path) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  moosk::strref leaf;
  struct tnode *dir = resolve_parent(path, &leaf);
  if (!dir || leaf.empty())
    return MOOSK_ENOENT;
  unsigned idx;
  struct tnode *n = find_kid(dir, leaf, &idx);
  if (!n)
    return MOOSK_ENOENT;
  if (!n->is_dir)
    return MOOSK_EINVAL; /* no ENOTDIR in the moosk errno set */
  if (n->kids.size())
    return MOOSK_ENOTEMPTY;
  for (unsigned i = idx; i + 1 < dir->kids.size(); i++)
    dir->kids[i] = dir->kids[i + 1];
  dir->kids.length--;
  node_free(n);
  return 0;
}

static void fill_stat(struct tnode *n, struct vfs_stat *st) {
  st->size = n->is_dir ? n->kids.size() : n->data.size();
  st->mode = n->is_dir ? VFS_S_IFDIR : 0;
}

static int tmpfs_stat(struct vfs_node *node, struct vfs_stat *st) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  fill_stat((struct tnode *)node->priv, st);
  return 0;
}

static int tmpfs_release(struct vfs_node *node) {
  (void)node; /* tree nodes are shared, nothing per-lookup to release */
  return 0;
}

static long tmpfs_read(struct vfs_file *f, void *buf, size_t len,
                       uint64_t off) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *n = (struct tnode *)f->priv;
  if (n->is_dir)
    return MOOSK_EISDIR;
  if (off >= n->data.size())
    return 0;
  size_t avail = n->data.size() - (size_t)off;
  size_t ncopy = len < avail ? len : avail;
  memcpy(buf, n->data.data() + off, ncopy);
  return (long)ncopy;
}

static long tmpfs_write(struct vfs_file *f, const void *buf, size_t len,
                        uint64_t off) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *n = (struct tnode *)f->priv;
  if (n->is_dir)
    return MOOSK_EISDIR;
  if (off + len > n->data.capacity)
    n->data.resize((unsigned)(off + len));
  memcpy(n->data.data() + off, buf, len);
  if (off + len > n->data.size())
    n->data.length = (unsigned)(off + len);
  return (long)len;
}

static long tmpfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name,
                          size_t cap) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *n = (struct tnode *)f->priv;
  if (!n->is_dir)
    return MOOSK_EINVAL;
  if (*cookie >= n->kids.size())
    return 0;
  struct tnode *kid = n->kids[(unsigned)*cookie];
  if (kid->name.size() > cap)
    return MOOSK_ERANGE;
  memcpy(name, kid->name.data(), kid->name.size());
  (*cookie)++;
  return (long)kid->name.size();
}

static int tmpfs_fstat(struct vfs_file *f, struct vfs_stat *st) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  fill_stat((struct tnode *)f->priv, st);
  return 0;
}

static int tmpfs_close(struct vfs_file *f) {
  (void)f; /* nodes are shared, nothing per-handle to release */
  return 0;
}

int fs_tmpfs_mount(moosk::strref path) {
  if (!root) {
    root = node_new(moosk::strref(), true);
    if (!root)
      return MOOSK_ENOMEM;
  }
  return vfs_mount(path, &tmpfs_ops);
}

} /* namespace moos */
