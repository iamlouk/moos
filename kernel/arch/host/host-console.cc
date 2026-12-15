/* host-console.cc — the hosted core's console channel and the host-dir
 * filesystem backend:
 *   - uart_ops "host-pipe": tx = host fd write, rx = a ring fed from a host
 *     fd (host_console_pump, called by the waitq loop when input is needed)
 *   - hostfs: a vfs_ops backend mapping a moosk mount path onto a host
 *     directory via POSIX calls — the hosted equivalent of the QEMU 9p share
 *     (the runner picks the host dir) */
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "console.hh"
#include "host-glue.hh"
#include "platform.hh"
#include "sched.hh"
#include "vfs.hh"

namespace moos {

/* ---- host-pipe console channel ---- */
#define RX_CAP 4096
static int g_in_fd = 0, g_out_fd = 1;
static char rx_ring[RX_CAP];
static unsigned rx_head, rx_tail, rx_drops;

static void host_putc(uintptr_t base, char c) {
  (void)base;
  ssize_t rc = write(g_out_fd, &c, 1);
  (void)rc;
}
static void host_puts(uintptr_t base, moosk::strref s) {
  (void)base;
  size_t off = 0;
  while (off < s.size()) {
    ssize_t rc = write(g_out_fd, s.data() + off, s.size() - off);
    if (rc <= 0)
      return;
    off += (size_t)rc;
  }
}
static int host_getc_nb(void) {
  if (rx_head == rx_tail)
    return -1;
  char c = rx_ring[rx_tail];
  rx_tail = (rx_tail + 1) % RX_CAP;
  return (unsigned char)c;
}
static bool host_rx_pending(void) { return rx_head != rx_tail; }
static void host_rx_push(char c) {
  unsigned next = (rx_head + 1) % RX_CAP;
  if (next == rx_tail) {
    rx_drops++;
    return;
  }
  rx_ring[rx_head] = c;
  rx_head = next;
}
static unsigned host_rx_drops(void) { return rx_drops; }
static void host_rx_isr(void) { host_console_pump(0); }

static const struct uart_ops host_pipe_ops = {
    .name = "host-pipe",
    .init = [](uintptr_t, uint32_t) {},
    .putc = host_putc,
    .puts = host_puts,
    .irq_enable = [](uintptr_t) {},
    .rx_isr = host_rx_isr,
    .getc_nb = host_getc_nb,
    .rx_pending = host_rx_pending,
    .rx_push = host_rx_push,
    .rx_drops = host_rx_drops,
};

void host_console_init(int in_fd, int out_fd, int err_fd) {
  (void)err_fd; /* panics go through earlycon (fd 2) directly */
  g_in_fd = in_fd;
  g_out_fd = out_fd;
  platform_uart_ops = &host_pipe_ops;
  console_init(&host_pipe_ops, 0, 0);
}

/* feed the boot channel's rx ring from the host fd; blocks up to timeout_ms
 * (0xffffffff = forever) waiting for input */
void host_console_pump(unsigned timeout_ms) {
  struct pollfd pfd = {.fd = g_in_fd, .events = POLLIN, .revents = 0};
  int rc = poll(&pfd, 1, timeout_ms == 0xffffffffu ? -1 : (int)timeout_ms);
  if (rc <= 0 || !(pfd.revents & POLLIN))
    return;
  char buf[256];
  ssize_t n = read(g_in_fd, buf, sizeof(buf));
  if (n <= 0)
    return;
  struct console *c = console_boot();
  for (ssize_t i = 0; i < n; i++)
    con_rx_push(c, buf[i]);
}

/* ---- hostfs: moosk VFS node backend over a host directory ---- */
/* host-side cap for a resolved path copied into a NUL-terminated buffer
 * (the one place a NUL is added — see cpath); moosk paths themselves are
 * unbounded, a longer one fails with ENAMETOOLONG (never silently truncated
 * — a truncated path would address a DIFFERENT host file) */
#define HOST_PATH_MAX 4096
static char
    g_root[HOST_PATH_MAX]; /* the host dir this backend is mounted from */
static size_t g_root_len;

static moosk::string host_path(moosk::strref rel) {
  moosk::string out;
  out.push(g_root, (unsigned)g_root_len);
  if (!rel.empty() && rel.data()[0] != '/')
    out.push("/", 1);
  out.push(rel);
  return out;
}

/* moosk::string is not NUL-terminated by contract; the host libc wants a
 * C string, so copy into a caller buffer (the one place a NUL is added).
 * NULL when the path does not fit — callers report ENAMETOOLONG rather than
 * stat a truncated path. */
static const char *cpath(const moosk::string &s, char *buf, size_t cap) {
  if (s.size() >= cap)
    return NULL;
  memcpy(buf, s.data(), s.size());
  buf[s.size()] = 0;
  return buf;
}

/* map the host errno to a moosk one (raw -1 from POSIX confused the
 * loader; unmapped cases fall back to EIO) */
static int host_errno(void) {
  switch (errno) {
  case ENOENT:
    return MOOSK_ENOENT;
  case EACCES:
    return MOOSK_EACCES;
  case EISDIR:
    return MOOSK_EISDIR;
  case ENOTEMPTY:
    return MOOSK_ENOTEMPTY;
  case ENOSPC:
    return MOOSK_ENOSPC;
  case ENOMEM:
    return MOOSK_ENOMEM;
  case EINVAL:
    return MOOSK_EINVAL;
  default:
    return MOOSK_EIO;
  }
}

/* handler forward decls so the ops table can be defined before them */
static int hostfs_lookup(moosk::strref path, struct vfs_node *out);
static int hostfs_open(struct vfs_node *n, uint32_t flags,
                       struct vfs_file *out);
static int hostfs_create(moosk::strref path, uint32_t flags,
                         struct vfs_file *out);
static int hostfs_mkdir(moosk::strref path);
static int hostfs_unlink(moosk::strref path);
static int hostfs_rmdir(moosk::strref path);
static int hostfs_stat(struct vfs_node *n, struct vfs_stat *st);
static int hostfs_release(struct vfs_node *n);
static long hostfs_read(struct vfs_file *f, void *buf, size_t len,
                        uint64_t off);
static long hostfs_write(struct vfs_file *f, const void *buf, size_t len,
                         uint64_t off);
static long hostfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name,
                           size_t cap);
static int hostfs_fstat(struct vfs_file *f, struct vfs_stat *st);
static int hostfs_close(struct vfs_file *f);
static int hostfs_dup(struct vfs_file *f, struct vfs_file *out);

static const struct vfs_ops hostfs_ops = {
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

struct host_node {
  char *path; /* resolved host path, owned */
};
struct host_file {
  int fd;
  char *path; /* owned, for fstat/readdir */
};

static int hostfs_lookup(moosk::strref path, struct vfs_node *out) {
  moosk::string hp = host_path(path);
  char buf[HOST_PATH_MAX];
  const char *p = cpath(hp, buf, sizeof(buf));
  if (!p)
    return MOOSK_ENAMETOOLONG;
  struct stat st;
  if (stat(p, &st) != 0)
    return host_errno();
  struct host_node *n = (struct host_node *)calloc(1, sizeof(*n));
  if (!n)
    return MOOSK_ENOMEM;
  n->path = strdup(buf);
  out->ops = &hostfs_ops;
  out->priv = n;
  return 0;
}

static int hostfs_open(struct vfs_node *n, uint32_t flags,
                       struct vfs_file *out) {
  struct host_node *hn = (struct host_node *)n->priv;
  int oflags = O_RDONLY;
  if ((flags & VFS_O_RDWR) == VFS_O_RDWR)
    oflags = O_RDWR;
  else if (flags & VFS_O_WRONLY)
    oflags = O_WRONLY;
  if (flags & VFS_O_DIRECTORY)
    oflags |= O_DIRECTORY;
  int fd = open(hn->path, oflags);
  if (fd < 0)
    return host_errno();
  struct host_file *hf = (struct host_file *)calloc(1, sizeof(*hf));
  if (!hf) {
    close(fd);
    return MOOSK_ENOMEM;
  }
  hf->fd = fd;
  hf->path = strdup(hn->path);
  out->ops = &hostfs_ops;
  out->priv = hf;
  free(hn->path);
  free(hn);
  return 0;
}

static int hostfs_create(moosk::strref path, uint32_t flags,
                         struct vfs_file *out) {
  (void)flags;
  moosk::string hp = host_path(path);
  char buf[HOST_PATH_MAX];
  const char *p = cpath(hp, buf, sizeof(buf));
  if (!p)
    return MOOSK_ENAMETOOLONG;
  int fd = open(p, O_WRONLY | O_CREAT, 0644);
  if (fd < 0)
    return host_errno();
  struct host_file *hf = (struct host_file *)calloc(1, sizeof(*hf));
  if (!hf) {
    close(fd);
    return MOOSK_ENOMEM;
  }
  hf->fd = fd;
  hf->path = strdup(buf);
  out->ops = &hostfs_ops;
  out->priv = hf;
  return 0;
}

static int hostfs_mkdir(moosk::strref path) {
  moosk::string hp = host_path(path);
  char buf[HOST_PATH_MAX];
  const char *p = cpath(hp, buf, sizeof(buf));
  if (!p)
    return MOOSK_ENAMETOOLONG;
  return mkdir(p, 0755) ? host_errno() : 0;
}
static int hostfs_unlink(moosk::strref path) {
  moosk::string hp = host_path(path);
  char buf[HOST_PATH_MAX];
  const char *p = cpath(hp, buf, sizeof(buf));
  if (!p)
    return MOOSK_ENAMETOOLONG;
  return unlink(p) ? host_errno() : 0;
}
static int hostfs_rmdir(moosk::strref path) {
  moosk::string hp = host_path(path);
  char buf[HOST_PATH_MAX];
  const char *p = cpath(hp, buf, sizeof(buf));
  if (!p)
    return MOOSK_ENAMETOOLONG;
  return rmdir(p) ? host_errno() : 0;
}
static int hostfs_stat(struct vfs_node *n, struct vfs_stat *st) {
  struct host_node *hn = (struct host_node *)n->priv;
  struct stat s;
  if (stat(hn->path, &s) != 0)
    return host_errno();
  st->size = (uint64_t)s.st_size;
  st->mode = S_ISDIR(s.st_mode) ? VFS_S_IFDIR : VFS_S_IFREG;
  return 0;
}
static int hostfs_release(struct vfs_node *n) {
  struct host_node *hn = (struct host_node *)n->priv;
  if (hn) {
    free(hn->path);
    free(hn);
  }
  return 0;
}
static long hostfs_read(struct vfs_file *f, void *buf, size_t len,
                        uint64_t off) {
  struct host_file *hf = (struct host_file *)f->priv;
  ssize_t n = pread(hf->fd, buf, len, (off_t)off);
  if (n < 0)
    return host_errno();
  return (long)n;
}
static long hostfs_write(struct vfs_file *f, const void *buf, size_t len,
                         uint64_t off) {
  struct host_file *hf = (struct host_file *)f->priv;
  ssize_t n = pwrite(hf->fd, buf, len, (off_t)off);
  if (n < 0)
    return host_errno();
  return (long)n;
}
static long hostfs_readdir(struct vfs_file *f, uint64_t *cookie, char *name,
                           size_t cap) {
  struct host_file *hf = (struct host_file *)f->priv;
  DIR *d = opendir(hf->path);
  if (!d)
    return host_errno();
  uint64_t i = 0;
  struct dirent *e;
  long ret = 0;
  while ((e = readdir(d))) {
    if (i++ < *cookie)
      continue;
    size_t n = strlen(e->d_name);
    if (n > cap) {
      ret = MOOSK_ENAMETOOLONG;
      break;
    }
    memcpy(name, e->d_name, n);
    *cookie = i;
    ret = (long)n;
    break;
  }
  closedir(d);
  return ret;
}
static int hostfs_fstat(struct vfs_file *f, struct vfs_stat *st) {
  struct host_file *hf = (struct host_file *)f->priv;
  struct stat s;
  if (fstat(hf->fd, &s) != 0)
    return host_errno();
  st->size = (uint64_t)s.st_size;
  st->mode = S_ISDIR(s.st_mode) ? VFS_S_IFDIR : VFS_S_IFREG;
  return 0;
}
static int hostfs_close(struct vfs_file *f) {
  struct host_file *hf = (struct host_file *)f->priv;
  if (!hf)
    return MOOSK_EBADF;
  close(hf->fd);
  free(hf->path);
  free(hf);
  f->priv = NULL;
  return 0;
}
static int hostfs_dup(struct vfs_file *f, struct vfs_file *out) {
  struct host_file *hf = (struct host_file *)f->priv;
  int fd = dup(hf->fd);
  if (fd < 0)
    return host_errno();
  struct host_file *nf = (struct host_file *)calloc(1, sizeof(*nf));
  if (!nf) {
    close(fd);
    return MOOSK_ENOMEM;
  }
  nf->fd = fd;
  nf->path = strdup(hf->path);
  out->ops = &hostfs_ops;
  out->priv = nf;
  return 0;
}

int host_mount_hostfs(moosk::strref host_dir, moosk::strref mnt) {
  if (host_dir.size() >= sizeof(g_root))
    return MOOSK_ENAMETOOLONG;
  memcpy(g_root, host_dir.data(), host_dir.size());
  g_root[host_dir.size()] = 0;
  g_root_len = host_dir.size();
  return vfs_mount(mnt, &hostfs_ops);
}

} /* namespace moos */
