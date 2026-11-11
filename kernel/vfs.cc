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
  const struct vfs_ops *ops;
  size_t len;
};

static struct mount mounts[NMOUNTS];
static unsigned nmounts;

int vfs_mount(const char *path, const struct vfs_ops *ops) {
  if (nmounts >= NMOUNTS)
    return MOOSK_ENOMEM;
  size_t len = strlen(path);
  if (len >= VFS_PATH)
    return MOOSK_EINVAL; /* validate BEFORE claiming the slot: a failed
                           * mount must not leave a zeroed entry that
                           * find_mount matches against every path */
  struct mount *m = &mounts[nmounts++];
  memcpy(m->path, path, len + 1);
  m->len = len;
  m->ops = ops;
  return 0;
}

static struct mount *find_mount(const char *path, const char **rest) {
  struct mount *best = NULL;
  for (unsigned i = 0; i < nmounts; i++) {
    struct mount *m = &mounts[i];
    if (strncmp(m->path, path, m->len) != 0)
      continue;
    /* deeper mounts must end at a component boundary; "/" (len 1)
     * matches every absolute path */
    if (m->len > 1 && path[m->len] && path[m->len] != '/')
      continue;
    if (!best || m->len > best->len)
      best = m;
  }
  if (!best)
    return NULL;
  const char *r = path + best->len;
  while (*r == '/')
    r++;
  *rest = r;
  return best;
}

int vfs_open(const char *path, uint32_t flags, struct vfs_file *out) {
  const char *rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  memset(out, 0, sizeof(*out));
  return m->ops->open(rest, flags, out);
}

int vfs_mkdir(const char *path) {
  const char *rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  return m->ops->mkdir(rest);
}

int vfs_unlink(const char *path) {
  const char *rest;
  struct mount *m = find_mount(path, &rest);
  if (!m)
    return MOOSK_ENOENT;
  return m->ops->unlink(rest);
}

int vfs_stat(const char *path, struct vfs_stat *st) {
  const char *rest;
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

int vfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name, size_t cap) {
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
int vfs_path_join(char *out, size_t cap, const char *base, const char *name) {
  if (!name || !*name || cap < 2)
    return MOOSK_EINVAL;

  size_t starts[VFS_PATH / 2 + 1]; /* offsets of each written segment */
  size_t nseg = 0, n = 1;
  out[0] = '/';
  out[1] = 0;

  /* relative names resolve their segments against base's */
  const char *parts[2];
  int nparts;
  if (*name == '/') {
    parts[0] = name;
    nparts = 1;
  } else {
    if (!base || !*base)
      return MOOSK_EINVAL;
    parts[0] = base;
    parts[1] = name;
    nparts = 2;
  }

  for (int i = 0; i < nparts; i++) {
    const char *p = parts[i];
    while (*p) {
      while (*p == '/')
        p++;
      const char *seg = p;
      while (*p && *p != '/')
        p++;
      size_t len = (size_t)(p - seg);
      if (!len)
        break;
      if (len == 1 && seg[0] == '.')
        continue;
      if (len == 2 && seg[0] == '.' && seg[1] == '.') {
        if (nseg) {
          n = starts[--nseg]; /* pop: truncate back before the segment */
          out[n] = 0;
        }
        continue;
      }
      if (nseg >= sizeof(starts) / sizeof(*starts))
        return MOOSK_ENAMETOOLONG;
      if (n + 1 + len >= cap)
        return MOOSK_ENAMETOOLONG;
      starts[nseg++] = n;
      if (n > 1) /* no separator right after the root '/' */
        out[n++] = '/';
      memcpy(out + n, seg, len);
      n += len;
      out[n] = 0;
    }
  }
  return 0;
}
} /* namespace moos */
