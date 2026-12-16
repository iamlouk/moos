/* tmpfs: in-memory VFS backend. A tree of nodes under one global root;
 * file payload is a growable moosk::buf<char>. All ops take tmpfs_lock
 * (a sleep_lock): 9p ops can sleep and drop the BKL, so the tree needs
 * a real lock. One instance, shared by every tmpfs mount point. */
#include <stdint.h>

#include "fs/tmpfs.hh"
#include "moosk/moosk.hh"
#include "printk.hh" /* panic */
#include "sched.hh"  /* sleep_lock */
#include "vfs.hh"
namespace moos {

struct tnode {
  moosk::string name;
  bool is_dir = false;
  struct tnode *parent = NULL; /* NULL while detached (unlinked) or root */
  /* refs = the tree link (while attached) + each open handle + each
   * outstanding looked-up node. unlink/rmdir detach the node and drop
   * the tree ref, but an open handle keeps it alive: read/write on an
   * fd whose path was unlinked still work (POSIX unlink-while-open). */
  unsigned refs = 1;
  moosk::buf<char> data;           /* file payload */
  moosk::buf<struct tnode *> kids; /* dir children (owned) */
};

/* moosk::buf lengths are unsigned: a file can never exceed this, a write
 * past it fails loudly instead of truncating the size to 32 bits */
#define TMPFS_MAX_SIZE 0xffffffffULL

static struct tnode *root; /* allocated by the first mount */
static sleep_lock tmpfs_lock("tmpfs");

static int tmpfs_root(struct vfs_node *out);
static int tmpfs_lookup_at(struct vfs_node *base, moosk::strref rel,
                           struct vfs_node *out);
static int tmpfs_open(struct vfs_node *n, uint32_t flags, struct vfs_file *out);
static int tmpfs_create(moosk::strref path, uint32_t flags,
                        struct vfs_file *out);
static int tmpfs_mkdir_at(struct vfs_node *dir, moosk::strref leaf);
static int tmpfs_unlink_at(struct vfs_node *dir, moosk::strref leaf);
static int tmpfs_rmdir_at(struct vfs_node *dir, moosk::strref leaf);
static int tmpfs_rename_at(struct vfs_node *old_dir, moosk::strref old_leaf,
                           struct vfs_node *new_dir, moosk::strref new_leaf);
static int tmpfs_stat(struct vfs_node *n, struct vfs_stat *st);
static int tmpfs_release(struct vfs_node *n);
static long tmpfs_read(struct vfs_file *f, void *buf, size_t len, uint64_t off);
static long tmpfs_write(struct vfs_file *f, const void *buf, size_t len,
                        uint64_t off);
static long tmpfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name,
                          size_t cap);
static int tmpfs_fstat(struct vfs_file *f, struct vfs_stat *st);
static int tmpfs_truncate(struct vfs_file *f, uint64_t size);
static int tmpfs_close(struct vfs_file *f);

static const struct vfs_ops tmpfs_ops = {
    .name = "tmpfs",
    .root = tmpfs_root,
    .lookup_at = tmpfs_lookup_at,
    .open = tmpfs_open,
    .create = tmpfs_create,
    .mkdir_at = tmpfs_mkdir_at,
    .unlink_at = tmpfs_unlink_at,
    .rmdir_at = tmpfs_rmdir_at,
    .rename_at = tmpfs_rename_at,
    .stat = tmpfs_stat,
    .release = tmpfs_release,
    .read = tmpfs_read,
    .write = tmpfs_write,
    .readdir = tmpfs_readdir,
    .fstat = tmpfs_fstat,
    .truncate = tmpfs_truncate,
    .close = tmpfs_close,
    .dup = nullptr, /* tmpfs files are not shareable across tasks */
    /* no poll ops: regular files are always ready (the vfs default) */
    .poll = nullptr,
    .poll_arm = nullptr,
    .poll_disarm = nullptr,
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

/* resolve `path` relative to `start` ("" = start itself); "." is
 * skipped, ".." goes to the parent, and a segment below a non-directory
 * resolves to NULL ("file/x" must not resolve to "file"). */
static struct tnode *resolve_from(struct tnode *start, moosk::strref path) {
  struct tnode *cur = start;
  unsigned off = 0;
  while (off < path.size()) {
    unsigned slash = off;
    while (slash < path.size() && path[slash] != '/')
      slash++;
    if (slash > off) {
      moosk::strref seg = path.slice(off, slash);
      if (seg.size() == 1 && seg[0] == '.') {
        /* skip */
      } else if (seg.size() == 2 && seg[0] == '.' && seg[1] == '.') {
        if (cur->parent)
          cur = cur->parent;
      } else {
        if (!cur->is_dir)
          return NULL;
        struct tnode *kid = find_kid(cur, seg, NULL);
        if (!kid)
          return NULL;
        cur = kid;
      }
    }
    off = slash + 1;
  }
  return cur;
}

/* resolve a mount-relative path from the mount root */
static struct tnode *resolve(moosk::strref path) {
  return resolve_from(root, path);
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

/* drop one ref (tree link, handle or looked-up node); frees at 0.
 * Callers hold tmpfs_lock. */
static void node_unref(struct tnode *n) {
  if (!n->refs)
    panic("tmpfs: unref of '%v' with no refs (double release)\n",
          n->name.ref().arg());
  if (--n->refs == 0)
    node_free(n);
}

/* the mount point itself as a node: the shared root (refcounted) */
static int tmpfs_root(struct vfs_node *out) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  root->refs++;
  out->ops = &tmpfs_ops;
  out->priv = root;
  return 0;
}

/* resolve rel against the base node (the tmpfs node IS the vfs node priv) */
static int tmpfs_lookup_at(struct vfs_node *base, moosk::strref rel,
                           struct vfs_node *out) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *n = resolve_from((struct tnode *)base->priv, rel);
  if (!n)
    return MOOSK_ENOENT;
  n->refs++; /* the looked-up node holds one ref (open consumes it) */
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
    n->parent = dir;
    dir->kids.push(n); /* tree link: n->refs is already 1 */
  }
  if ((flags & VFS_O_DIRECTORY) && !n->is_dir)
    return MOOSK_EINVAL; /* no ENOTDIR in the moosk errno set */
  if (!(flags & VFS_O_DIRECTORY) && n->is_dir)
    return MOOSK_EISDIR;
  n->refs++; /* the handle takes one ref (resolve() took none) */
  out->ops = &tmpfs_ops;
  out->priv = n;
  return 0;
}

/* detach kid[idx] from dir and drop the tree ref (the node survives
 * while a handle or looked-up node holds a ref) */
static void detach_kid(struct tnode *dir, unsigned idx) {
  struct tnode *n = dir->kids[idx];
  for (unsigned i = idx; i + 1 < dir->kids.size(); i++)
    dir->kids[i] = dir->kids[i + 1];
  dir->kids.length--;
  n->parent = NULL;
  node_unref(n);
}

static int tmpfs_mkdir_at(struct vfs_node *dir_node, moosk::strref leaf) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *dir = (struct tnode *)dir_node->priv;
  if (!dir->is_dir)
    return MOOSK_EINVAL; /* no ENOTDIR in the moosk errno set */
  if (leaf.empty())
    return MOOSK_EINVAL;
  if (find_kid(dir, leaf, NULL))
    return MOOSK_EEXIST;
  struct tnode *n = node_new(leaf, true);
  if (!n)
    return MOOSK_ENOMEM;
  n->parent = dir;
  dir->kids.push(n);
  return 0;
}

static int tmpfs_unlink_at(struct vfs_node *dir_node, moosk::strref leaf) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *dir = (struct tnode *)dir_node->priv;
  if (!dir->is_dir)
    return MOOSK_EINVAL;
  unsigned idx;
  struct tnode *n = find_kid(dir, leaf, &idx);
  if (!n)
    return MOOSK_ENOENT;
  if (n->is_dir)
    return n->kids.size() ? MOOSK_ENOTEMPTY : MOOSK_EISDIR;
  detach_kid(dir, idx);
  return 0;
}

/* rmdir: only an empty directory (unlink stays file-only) */
static int tmpfs_rmdir_at(struct vfs_node *dir_node, moosk::strref leaf) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *dir = (struct tnode *)dir_node->priv;
  if (!dir->is_dir)
    return MOOSK_EINVAL;
  unsigned idx;
  struct tnode *n = find_kid(dir, leaf, &idx);
  if (!n)
    return MOOSK_ENOENT;
  if (!n->is_dir)
    return MOOSK_EINVAL; /* no ENOTDIR in the moosk errno set */
  if (n->kids.size())
    return MOOSK_ENOTEMPTY;
  detach_kid(dir, idx);
  return 0;
}

/* rename within tmpfs: re-link the node (atomic under tmpfs_lock).
 * An existing dest is replaced (TRUNC semantics); type mismatches fail
 * like POSIX (file onto dir = EISDIR, dir onto file = ENOTDIR->EINVAL,
 * dir onto non-empty dir = ENOTEMPTY). */
static int tmpfs_rename_at(struct vfs_node *old_dir_node,
                           moosk::strref old_leaf,
                           struct vfs_node *new_dir_node,
                           moosk::strref new_leaf) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *old_dir = (struct tnode *)old_dir_node->priv;
  struct tnode *new_dir = (struct tnode *)new_dir_node->priv;
  if (!old_dir->is_dir || !new_dir->is_dir)
    return MOOSK_EINVAL;
  if (old_leaf.empty() || new_leaf.empty())
    return MOOSK_EINVAL;
  unsigned old_idx, new_idx;
  struct tnode *n = find_kid(old_dir, old_leaf, &old_idx);
  if (!n)
    return MOOSK_ENOENT;
  struct tnode *dest = find_kid(new_dir, new_leaf, &new_idx);
  if (dest) {
    if (dest->is_dir != n->is_dir)
      return n->is_dir ? MOOSK_EINVAL : MOOSK_EISDIR;
    if (dest->is_dir && dest->kids.size())
      return MOOSK_ENOTEMPTY;
    detach_kid(new_dir, new_idx); /* TRUNC: the dest node goes away */
  }
  /* unlink from the old parent, re-link under the new name/parent */
  for (unsigned i = old_idx; i + 1 < old_dir->kids.size(); i++)
    old_dir->kids[i] = old_dir->kids[i + 1];
  old_dir->kids.length--;
  n->parent = new_dir;
  n->name = new_leaf;
  new_dir->kids.push(n); /* tree ref moves over, no refcount change */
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
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  node_unref((struct tnode *)node->priv);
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
  /* overflow-safe: buf lengths are unsigned, a bigger file can't be
   * represented — fail loudly instead of truncating (off + len) */
  if (off > TMPFS_MAX_SIZE || len > TMPFS_MAX_SIZE - off)
    return MOOSK_ENOSPC;
  /* a user-chosen offset can ask for more memory than exists: report it
   * instead of taking the grow-or-die path */
  if (off + len > n->data.capacity &&
      !n->data.try_resize((unsigned)(off + len)))
    return MOOSK_ENOMEM;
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

/* set the size: shrink drops the tail, grow extends and zero-fills the gap
 * (the buffer keeps the old bytes past a shrink, so the fill is explicit) */
static int tmpfs_truncate(struct vfs_file *f, uint64_t size) {
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  struct tnode *n = (struct tnode *)f->priv;
  if (n->is_dir)
    return MOOSK_EISDIR;
  if (size > TMPFS_MAX_SIZE)
    return MOOSK_ENOSPC;
  unsigned old = n->data.size();
  if (size > old) {
    if (size > n->data.capacity && !n->data.try_resize((unsigned)size))
      return MOOSK_ENOMEM;
    memset(n->data.data() + old, 0, (size_t)(size - old));
    n->data.length = (unsigned)size;
  } else if (size < old) {
    n->data.length = (unsigned)size;
  }
  return 0;
}

static int tmpfs_close(struct vfs_file *f) {
  /* the handle's ref goes away here (the node may have been unlinked
   * while open — it is freed only when the last ref drops) */
  moosk::guard<sleep_lock> g(&tmpfs_lock);
  node_unref((struct tnode *)f->priv);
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
