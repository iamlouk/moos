/* Minimal VFS: mount table, longest-prefix resolution. */
#include <stdint.h>

#include "moosk/moosk.h"
#include "printk.h"
#include "util.h"
#include "vfs.h"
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
  struct mount *m = &mounts[nmounts++];
  size_t len = strlen(path);
  if (len >= sizeof(m->path))
    return MOOSK_EINVAL;
  memcpy(m->path, path, len + 1);
  m->path[len] = 0;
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

int vfs_path_join(char *out, size_t cap, const char *base, const char *name) {
  if (!name || !*name)
    return MOOSK_EINVAL;
  if (*name == '/') {
    if (strlen(name) >= cap)
      return MOOSK_ENAMETOOLONG;
    memcpy(out, name, strlen(name) + 1);
    return 0;
  }
  size_t n = strlen(base);
  if (n + 1 + strlen(name) >= cap)
    return MOOSK_ENAMETOOLONG;
  memcpy(out, base, n); /* NOLINT(bugprone-not-null-terminated-result)
                           terminator comes from the name copy below */
  if (n && out[n - 1] != '/')
    out[n++] = '/';
  memcpy(out + n, name, strlen(name) + 1);
  return 0;
}
} /* namespace moos */
