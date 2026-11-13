/* Minimal VFS: mount table, longest-prefix resolution. */
#include <stdint.h>

#include "moosk/moosk.hh"
#include "printk.hh"
#include "util.hh"
#include "vfs.hh"
namespace moos {

#define NMOUNTS 4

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
  if (path.empty() || path[0] != '/')
    return MOOSK_EINVAL; /* validate BEFORE claiming the slot: a failed
                           * mount must not leave an empty entry that
                           * find_mount matches against every path */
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

int vfs_open(moosk::strref path, uint32_t flags, struct vfs_file *out) {
  moosk::strref rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  memset(out, 0, sizeof(*out));
  return m->ops->open(rest, flags, out);
}

int vfs_mkdir(moosk::strref path) {
  moosk::strref rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  return m->ops->mkdir(rest);
}

int vfs_unlink(moosk::strref path) {
  moosk::strref rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  return m->ops->unlink(rest);
}

int vfs_stat(moosk::strref path, struct vfs_stat *st) {
  moosk::strref rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  return m->ops->stat(rest, st);
}

long vfs_read(struct vfs_file *f, void *buf, size_t len, uint64_t off) {
  return f->ops->read(f, buf, len, off);
}

long vfs_write(struct vfs_file *f, const void *buf, size_t len, uint64_t off) {
  return f->ops->write(f, buf, len, off);
}

long vfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name,
                 size_t cap) {
  return f->ops->readdir(f, cookie, name, cap);
}

int vfs_fstat(struct vfs_file *f, struct vfs_stat *st) {
  return f->ops->fstat(f, st);
}

int vfs_close(struct vfs_file *f) {
  if (!f)
    return MOOSK_EBADF;
  return f->ops->close(f);
}

/* join base + name, normalized: '/'-rooted, '.'/'..' resolved (a '..'
 * at the root stays at the root), duplicate slashes collapsed. out is
 * rebuilt from scratch and grows as needed, so there is no length cap. */
long vfs_path_join(moosk::string &out, moosk::strref base,
                   moosk::strref name) {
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
