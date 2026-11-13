/* Minimal VFS: mount table, longest-prefix resolution. */
#include <stdint.h>

#include "moosk/moosk.hh"
#include "printk.hh"
#include "util.hh"
#include "vfs.hh"
namespace moos {

#define NMOUNTS 4

struct mount {
  char path[VFS_PATH];
  size_t len;
  const struct vfs_ops *ops;
};

static struct mount mounts[NMOUNTS];
static unsigned nmounts;

int vfs_mount(moosk::strref path, const struct vfs_ops *ops) {
  if (nmounts >= NMOUNTS)
    return MOOSK_ENOMEM;
  if (path.size() >= VFS_PATH)
    return MOOSK_EINVAL; /* validate BEFORE claiming the slot: a failed
                           * mount must not leave a zeroed entry that
                           * find_mount matches against every path */
  struct mount *m = &mounts[nmounts++];
  memcpy(m->path, path.data(), path.size());
  m->path[path.size()] = 0;
  m->len = path.size();
  m->ops = ops;
  return 0;
}

/* longest mount prefix of path; *rest is the remainder with leading
 * slashes stripped */
static struct mount *find_mount(moosk::strref path, moosk::strref *rest) {
  struct mount *best = NULL;
  for (unsigned i = 0; i < nmounts; i++) {
    struct mount *m = &mounts[i];
    if (m->len > path.size())
      continue;
    if (!path.starts_with(moosk::strref(m->path, m->len)))
      continue;
    /* deeper mounts must end at a component boundary; "/" (len 1)
     * matches every absolute path */
    if (m->len > 1 && m->len < path.size() && path[m->len] != '/')
      continue;
    if (!best || m->len > best->len)
      best = m;
  }
  if (!best)
    return NULL;
  unsigned off = best->len;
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
 * at the root stays at the root), duplicate slashes collapsed */
long vfs_path_join(char *out, size_t cap, moosk::strref base,
                   moosk::strref name) {
  if (name.empty() || cap < 2)
    return MOOSK_EINVAL;

  size_t starts[VFS_PATH / 2 + 1]; /* offsets of each written segment */
  size_t nseg = 0, n = 1;
  out[0] = '/';
  out[1] = 0;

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
        if (nseg) {
          n = starts[--nseg]; /* pop: truncate back before the segment */
          out[n] = 0;
        }
        continue;
      }
      if (nseg >= sizeof(starts) / sizeof(*starts))
        return MOOSK_ENAMETOOLONG;
      if (n + 1 + seg.size() >= cap)
        return MOOSK_ENAMETOOLONG;
      starts[nseg++] = n;
      if (n > 1) /* no separator right after the root '/' */
        out[n++] = '/';
      memcpy(out + n, seg.data(), seg.size());
      n += seg.size();
      out[n] = 0;
    }
  }
  return (long)n;
}
} /* namespace moos */
