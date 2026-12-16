/* Kernel syscall layer: per-task fd table + cwd, dispatch, task exit.
 * Syscall handlers run with the task's address space active and the
 * kernel map is shared into every task space, so EVERY user pointer is
 * range-checked against the user window first (uvirt_check below) — a
 * task passing a kernel VA must get EFAULT, never a kernel-memory
 * read/write. */
#include <stdint.h>

#include "config.hh"
#include "console.hh"
#include "elf.hh"
#include "fs/pipe.hh"
#include "hal.hh"
#include "mm.hh"
#include "moosk/alloc.hh"
#include "net.hh"
#include "moosk/string.hh"
#include "platform.hh"
#include "moosk/syscall.hh"
#include "printk.hh"
#include "sched.hh"
#include "syscall.hh"
#include "time.hh"
#include "util.hh"
#include "vfs.hh"
namespace moos {

/* User VA layout, as offsets from the image's placement base (which is the
 * platform's window base unless the platform places each load itself):
 * code from the base up, the stack top at USTACK_OFF (grown down),
 * anonymous mmap from MMAP_OFF (grown up). */
#define USTACK_OFF 0x10000000UL
#define USTACK_PAGES cfg::syscall_ustack_pages
#define MMAP_OFF 0x20000000UL
#define MMAP_MAX 0x10000000UL

/* SPAWN argv cap: the kernel copies the user argv array into a stack
 * array of strref pairs (16 B each) before handing it to the loader */
#define SPAWN_ARGV_MAX cfg::syscall_spawn_argv_max

/* TRUST BOUNDARY: validate [p, p+len) against the user window before
 * the kernel dereferences a user pointer. Overflow-safe (len is checked
 * against the remaining window, not added to p). The window is the whole
 * area the platform reserved for user VAs, so a kernel address can never
 * pass; on the host runner (which has no MMU and places each load in its
 * own slot) the window spans all slots. */
static long uvirt_check(const void *p, size_t len) {
  if (!len) /* a zero-length buffer is dereferenced by nobody */
    return 0;
  uintptr_t a = (uintptr_t)p;
  uintptr_t top = task_uva_top();
  if (a < task_uva_base() || a >= top || len > (size_t)(top - a))
    return MOOSK_EFAULT;
  return 0;
}

/* the base the CURRENT task's user VA layout is measured from (set by the
 * loader; a kernel task or a task without an image has none) */
static uintptr_t current_window_base(void) {
  struct task *t = sched_current();
  return t && t->uva_base ? t->uva_base : task_uva_base();
}

/* a user (ptr, len) string argument: the whole range must be inside the
 * user window. No NUL is required or scanned for — the length is the
 * contract, so a caller cannot make the kernel read past its own buffer.
 * There is no separate length cap: the user window is the bound. */
static long ustr_check(const void *p, size_t len) {
  return uvirt_check(p, len);
}

struct ufd {
  bool inuse;
  struct vfs_file f;
  uint64_t pos;
};

struct task_fs {
  struct ufd fd[VFS_NOFILE];
  moosk::string cwd; /* owning, no length cap */
  /* the cwd as a resolved node: task_chdir only installs it after the
   * target resolved to a directory (cd /nonexistent fails), and holding
   * the node keeps the directory alive while it is the cwd. Zero ops =
   * not resolved yet (no fs mounted at fs_init time); the string above
   * still drives path resolution. */
  struct vfs_node cwd_node;
  uintptr_t mmap_base; /* this task's anonymous mmap window */
  uintptr_t mmap_top;
};

/* per-task fs context, lazily heap-allocated: inherited cwd, no fds */
static struct task_fs *fs_init(void) {
  struct task_fs *fs = (struct task_fs *)sched_ctx();
  if (fs)
    return fs;
  fs = (struct task_fs *)calloc(1, sizeof(*fs));
  if (!fs)
    return NULL;
  /* calloc zeroes the string, which is a valid empty SSO string; the
   * assignment below then just copies the inherited cwd in */
  fs->cwd = sched_init_cwd();
  /* resolve the inherited cwd into a node; before the first mount this
   * fails and the node stays zero (the string still drives resolution,
   * the next successful chdir installs the node) */
  if (vfs_lookup(fs->cwd.ref(), &fs->cwd_node))
    fs->cwd_node = {};
  fs->mmap_base = current_window_base() + MMAP_OFF;
  fs->mmap_top = fs->mmap_base;
  /* SPAWN2 fd duplication: install the fds the spawner passed us */
  struct task *self = sched_current();
  for (int i = 0; self && i < 2; i++) {
    long dfd = self->dup_fd[i];
    if (dfd >= 3 && dfd < VFS_NOFILE && self->dup_file[i].ops) {
      fs->fd[dfd].inuse = true;
      fs->fd[dfd].f = self->dup_file[i];
      fs->fd[dfd].pos = 0;
    }
  }
  sched_set_ctx(fs);
  return fs;
}

long task_path(moosk::string &out, moosk::strref name) {
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_ENOMEM; /* no fs ctx: out of memory */
  return vfs_path_join(out, task_cwd(), name);
}

void task_vfs_base(struct vfs_base *base) {
  struct task_fs *fs = fs_init();
  if (!fs) {
    base->node = NULL;
    base->path = moosk::strref();
    return;
  }
  base->node = fs->cwd_node.ops ? &fs->cwd_node : NULL;
  base->path = fs->cwd.ref();
}

static long fd_alloc(struct task_fs *fs) {
  /* 0-2 are the implicit console stdio (sys_read/write), never hand
   * them out: a file on fd 0 would shadow stdin and read() would
   * block on the console instead of the file */
  for (long i = 3; i < VFS_NOFILE; i++)
    if (!fs->fd[i].inuse) {
      fs->fd[i].inuse = true;
      fs->fd[i].pos = 0;
      return i;
    }
  return MOOSK_EMFILE;
}

static struct ufd *fd_get(struct task_fs *fs, long fd) {
  if (fd < 0 || fd >= VFS_NOFILE || !fs->fd[fd].inuse)
    return NULL;
  return &fs->fd[fd];
}

/* fd -> ufd for a syscall: NULL with *err set to EBADF for a closed or
 * out-of-range fd, ENOMEM when the task's fs ctx cannot be allocated */
static struct ufd *fd_ufd(long fd, long *err) {
  struct task_fs *fs = fs_init();
  struct ufd *u = fs ? fd_get(fs, fd) : nullptr;
  if (!u)
    *err = fs ? MOOSK_EBADF : MOOSK_ENOMEM;
  return u;
}

static long sys_write(long fd, const char *buf, size_t len) {
  long rc = uvirt_check(buf, len);
  if (rc)
    return rc;
  if (fd == 1 || fd == 2) { /* console stdout/stderr: the task's console */
    struct console *con = sched_con();
    if (!con || !con->ops)
      return MOOSK_ENODEV; /* no console channel: writing would vanish */
    { /* whole buffer, not per char: a print region, see console.hh */
      moosk::guard<sleep_lock> g(&con->tx);
      for (size_t i = 0; i < len; i++)
        con_putc(con, buf[i]);
    }
    return (long)len;
  }
  long err;
  struct ufd *ufd = fd_ufd(fd, &err); /* fd 0 is read-only: EBADF */
  if (!ufd)
    return err;
  long n = vfs_write(&ufd->f, buf, len, ufd->pos);
  if (n > 0)
    ufd->pos += (uint64_t)n;
  return n;
}

static long sys_read(long fd, char *buf, size_t len) {
  long rc = uvirt_check(buf, len);
  if (rc)
    return rc;
  if (fd == 0) { /* console stdin: the task's own console */
    struct console *con = sched_con();
    if (!con || !con->ops)
      return MOOSK_ENODEV; /* no console channel: nothing to read from */
    for (size_t i = 0; i < len; i++)
      buf[i] = (char)con_getc(con);
    return (long)len;
  }
  long err;
  struct ufd *ufd = fd_ufd(fd, &err); /* fd 1/2 are write-only: EBADF */
  if (!ufd)
    return err;
  long n = vfs_read(&ufd->f, buf, len, ufd->pos);
  if (n > 0)
    ufd->pos += (uint64_t)n;
  return n;
}

static long sys_open(moosk::strref path, long flags) {
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_ENOMEM;
  moosk::string abs;
  long n = task_path(abs, path);
  if (n < 0)
    return n;

  long fd = fd_alloc(fs);
  if (fd < 0)
    return fd;
  struct vfs_base base;
  task_vfs_base(&base);
  int rc = vfs_open_from(&base, abs.ref(), (uint32_t)flags, &fs->fd[fd].f);
  if (rc) {
    fs->fd[fd].inuse = false;
    return rc;
  }
  return fd;
}

static long sys_close(long fd) {
  long err;
  struct ufd *ufd = fd_ufd(fd, &err);
  if (!ufd)
    return err;
  int rc = vfs_close(&ufd->f);
  ufd->inuse = false;
  return rc;
}

/* lseek(2)-ish: reposition the fd's offset (ufd->pos), which read/write
 * then consume. Returns the new offset (>= 0) or a negative errno. */
static long sys_seek(long fd, long off, long whence) {
  long err;
  struct ufd *ufd = fd_ufd(fd, &err);
  if (!ufd)
    return err;
  uint64_t base;
  switch (whence) {
  case MOOSK_SEEK_SET:
    base = 0;
    break;
  case MOOSK_SEEK_CUR:
    base = ufd->pos;
    break;
  case MOOSK_SEEK_END: {
    struct vfs_stat st;
    long rc = vfs_fstat(&ufd->f, &st);
    if (rc)
      return rc; /* pipes etc. have no size: not seekable */
    base = st.size;
    break;
  }
  default:
    return MOOSK_EINVAL;
  }
  /* overflow-safe negative check: -(off+1)+1 never overflows, not even
   * for LONG_MIN */
  if (off < 0 && base < (uint64_t)(-(off + 1)) + 1)
    return MOOSK_EINVAL; /* would land before the start of the file */
  ufd->pos = base + (uint64_t)off;
  return (long)ufd->pos;
}

/* ftruncate(2)-ish: set the size of an open fd; a negative size is EINVAL
 * (the VFS takes an unsigned size) */
static long sys_truncate(long fd, long size) {
  if (size < 0)
    return MOOSK_EINVAL; /* the VFS takes an unsigned size */
  long err;
  struct ufd *ufd = fd_ufd(fd, &err);
  if (!ufd)
    return err;
  return vfs_ftruncate(&ufd->f, (uint64_t)size);
}

/* readdir(2)-ish: one entry name per call; *cookie is the in/out cursor,
 * 0 starts the iteration. Returns the name length, 0 = end, -errno. */
static long sys_readdir(long fd, uint64_t *cookie, char *name, size_t cap) {
  long rc = uvirt_check(cookie, sizeof(*cookie));
  if (rc)
    return rc;
  rc = uvirt_check(name, cap);
  if (rc)
    return rc;
  long err;
  struct ufd *ufd = fd_ufd(fd, &err);
  if (!ufd)
    return err;
  return vfs_readdir(&ufd->f, cookie, name, cap);
}

/* path-op boilerplate: resolve argv-style path(s) against the cwd, then
 * dispatch to the VFS (mkdir/unlink/rename are all resolved this way) */
static long sys_mkdir(moosk::strref path) {
  moosk::string abs;
  long n = task_path(abs, path);
  if (n < 0)
    return n;
  struct vfs_base base;
  task_vfs_base(&base);
  return vfs_mkdir_from(&base, abs.ref());
}

static long sys_unlink(moosk::strref path) {
  moosk::string abs;
  long n = task_path(abs, path);
  if (n < 0)
    return n;
  struct vfs_base base;
  task_vfs_base(&base);
  return vfs_unlink_from(&base, abs.ref());
}

static long sys_rename(moosk::strref oldp, moosk::strref newp) {
  moosk::string oldabs, newabs;
  long n = task_path(oldabs, oldp);
  if (n < 0)
    return n;
  n = task_path(newabs, newp);
  if (n < 0)
    return n;
  struct vfs_base base;
  task_vfs_base(&base);
  return vfs_rename_from(&base, oldabs.ref(), newabs.ref());
}

/* anonymous mmap: kernel-picked address, eager zero pages */
static long sys_mmap(long addr, long len, long prot, long flags) {
  (void)addr; /* hint ignored for now; the kernel picks */
  if (!(flags & MOOSK_MAP_ANON))
    return MOOSK_EINVAL;
  if (len <= 0 || len > (long)MMAP_MAX)
    return MOOSK_ENOMEM;
  if ((prot & ~(MOOSK_PROT_READ | MOOSK_PROT_WRITE)))
    return MOOSK_EINVAL;

  struct task_fs *fs = fs_init();
  void *aspace = sched_aspace();
  if (!fs || !aspace)
    return MOOSK_EBADF; /* no user address space (kernel task) */

  size_t npages = ((size_t)len + hal::page_mask) >> hal::page_shift;
  /* pow2 sizes land pow2-aligned so the buddy arena can use them */
  uintptr_t base = fs->mmap_top;
  if (!(len & (len - 1)))
    base = (base + (uintptr_t)len - 1) & ~((uintptr_t)len - 1);
  uintptr_t mmap_cap = fs->mmap_base + MMAP_MAX;
  if (base + npages * hal::page_size > mmap_cap)
    return MOOSK_ENOMEM;

  int err = 0;
  size_t mapped = 0;
  for (size_t i = 0; i < npages; i++) {
    void *kpage;
    int rc =
        hal::user_pages->map(aspace, base + i * hal::page_size,
                             MMU_PROT_R | MMU_PROT_W | MMU_PROT_USER, &kpage);
    if (rc) {
      err = rc;
      break;
    }
    mapped++;
  }
  if (err) {
    /* roll back what THIS call mapped: a partial failure must not leak
     * pages or leave a half-mapped region behind */
    for (size_t j = 0; j < mapped; j++)
      hal::user_pages->unmap(aspace, base + j * hal::page_size);
    return err;
  }
  fs->mmap_top = base + npages * hal::page_size;
  return (long)base;
}

/* munmap: release [addr, addr+len) of the anonymous mmap region (never
 * code/stack); both page-aligned. Unmapped pages inside the range are
 * skipped, mapped ones are unmapped and their physical pages freed. */
static long sys_munmap(long addr, long len) {
  if (len <= 0 || len > (long)MMAP_MAX)
    return MOOSK_EINVAL;
  uintptr_t base = (uintptr_t)addr;
  if ((base & hal::page_mask) || ((unsigned long)len & hal::page_mask))
    return MOOSK_EINVAL;
  void *aspace = sched_aspace();
  struct task_fs *fs = fs_init();
  if (!aspace || !fs)
    return MOOSK_EBADF; /* no user address space (kernel task) */
  if (base < fs->mmap_base || base + (uintptr_t)len > fs->mmap_base + MMAP_MAX)
    return MOOSK_EINVAL;
  size_t npages = (size_t)len >> hal::page_shift;
  for (size_t i = 0; i < npages; i++)
    hal::user_pages->unmap(aspace, base + i * hal::page_size);
  /* LIFO reuse: freeing the topmost region hands its VAs back to the mmap
   * bump pointer (a freed middle region keeps its VAs until task exit) */
  if (base + (size_t)len == fs->mmap_top)
    fs->mmap_top = base;
  return 0;
}

int task_chdir(moosk::strref path) {
  /* NO user-pointer check here: kernel tasks (the shell's cd) pass
   * kernel pointers legitimately. The syscall entry checks instead. */
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_ENOMEM;
  /* join into a temp: vfs_path_join clears its output first, and the
   * base it reads is fs->cwd itself */
  moosk::string abs;
  long n = vfs_path_join(abs, task_cwd(), path);
  if (n < 0)
    return (int)n;
  /* resolve the target and require a directory: the cwd becomes the
   * resolved NODE, so cd /nonexistent fails instead of storing a string
   * that never existed */
  struct vfs_node node;
  struct vfs_base base;
  task_vfs_base(&base);
  int rc = vfs_lookup_from(&base, abs.ref(), &node);
  if (rc)
    return rc;
  struct vfs_stat st;
  rc = vfs_node_stat(&node, &st);
  if (!rc && (st.mode & VFS_S_IFMT) != VFS_S_IFDIR)
    rc = MOOSK_EINVAL; /* no ENOTDIR in the moosk errno set */
  if (rc) {
    vfs_node_release(&node);
    return rc;
  }
  if (fs->cwd_node.ops)
    vfs_node_release(&fs->cwd_node);
  fs->cwd_node = node;
  fs->cwd = moosk::move(abs);
  return 0;
}

moosk::strref task_cwd(void) {
  struct task_fs *fs = fs_init();
  if (!fs)
    return moosk::strref("/");
  return fs->cwd.ref();
}

static long sys_chdir(moosk::strref path) { return task_chdir(path); }

static long sys_getcwd(char *buf, size_t len) {
  long rc = uvirt_check(buf, len);
  if (rc)
    return rc;
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_ENOMEM;
  size_t n = fs->cwd.size();
  if (n > len)
    return MOOSK_ERANGE;
  memcpy(buf, fs->cwd.data(), n);
  return (long)n;
}

/* ust is already range-checked by the caller, so no NULL case here */
static long stat_copy(const struct vfs_stat *st, struct moosk_stat *ust) {
  ust->size = st->size;
  ust->mode = st->mode;
  return 0;
}

static long sys_fstat(long fd, struct moosk_stat *ust) {
  long rc = uvirt_check(ust, sizeof(*ust));
  if (rc)
    return rc;
  long err;
  struct ufd *ufd = fd_ufd(fd, &err);
  if (!ufd)
    return err;
  struct vfs_stat st;
  rc = vfs_fstat(&ufd->f, &st);
  if (rc)
    return rc;
  return stat_copy(&st, ust);
}

static long sys_stat(moosk::strref path, struct moosk_stat *ust) {
  long rc = uvirt_check(ust, sizeof(*ust));
  if (rc)
    return rc;
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_ENOMEM;
  moosk::string abs;
  long n = task_path(abs, path);
  if (n < 0)
    return n;
  struct vfs_stat st;
  struct vfs_base base;
  task_vfs_base(&base);
  rc = vfs_stat_from(&base, abs.ref(), &st);
  if (rc)
    return rc;
  return stat_copy(&st, ust);
}

/*
 *
 * Full poll over a user pollfd array: each fd's readiness is checked
 * through the vfs poll hook (or the console for stdio), and when nothing
 * is ready the task parks on ONE private waitq that every polled fd
 * wakes through its vfs_poll_link registration (armed under sched_lock,
 * so check+enqueue and the producers' wake cannot miss each other) — a
 * real block in sched_wait_until_timeout, no busy-wait loop. The wait
 * itself lives in moos_kpoll (shared with in-kernel WASI poll_oneoff);
 * here the user array is copied in first (a thread sharing our aspace
 * could mutate it under us) and revents are written back at the end. */

static unsigned kpoll_ent_revents(struct moosk_kpoll_ent *e) {
  switch (e->kind) {
  case MOOSK_KPOLL_STDIN:
    /* PEEK only (rx_pending) — popping here would eat bytes meant for
     * another reader (the shell) sharing the console */
    if ((e->events & MOOSK_POLLIN) && con_rx_pending(e->con))
      return MOOSK_POLLIN;
    return 0;
  case MOOSK_KPOLL_STDOUT: /* console stdio is always writable */
    return (e->events & MOOSK_POLLOUT) ? MOOSK_POLLOUT : 0;
  case MOOSK_KPOLL_BAD:
    return MOOSK_POLLNVAL;
  case MOOSK_KPOLL_VFS:
  default:
    return vfs_poll(e->f, e->events);
  }
}

struct kpoll_ctx {
  struct moosk_kpoll_ent *ents;
  unsigned n;
};

/* combined pred for the multi-fd wait: recompute every entry's revents
 * (runs under sched_lock, irqs off) and report ready if any is nonzero */
static bool kpoll_pred(void *vctx) MOOSK_REQUIRES(sched_lock) {
  struct kpoll_ctx *c = (struct kpoll_ctx *)vctx;
  for (unsigned i = 0; i < c->n; i++) {
    c->ents[i].revents = kpoll_ent_revents(&c->ents[i]);
    if (c->ents[i].revents)
      return true;
  }
  return false;
}

/* arm/disarm entry i's poller link on its backend (no-op for stdio
 * stdout and bad fds) */
static void kpoll_arm_ent(struct moosk_kpoll_ent *e, struct waitq *pwq,
                          bool arm) {
  e->link.wq = pwq;
  if (e->kind == MOOSK_KPOLL_STDIN) {
    if (arm)
      con_poll_arm(e->con, &e->link);
    else
      con_poll_disarm(e->con, &e->link);
  } else if (e->kind == MOOSK_KPOLL_VFS) {
    if (arm)
      vfs_poll_arm(e->f, &e->link);
    else
      vfs_poll_disarm(e->f, &e->link);
  }
}

long moos_kpoll(struct moosk_kpoll_ent *ents, unsigned n, long timeout_ms) {
  if (n > MOOSK_KPOLL_MAX_ENTS)
    return MOOSK_EINVAL;
  unsigned ready = 0;
  for (unsigned i = 0; i < n; i++) {
    ents[i].revents = kpoll_ent_revents(&ents[i]);
    if (ents[i].revents)
      ready++;
  }
  if (!ready && timeout_ms != 0) { /* 0 = nonblocking: just the pass above */
    struct waitq pwq = {};         /* our single waitq, armed on every source */
    for (unsigned i = 0; i < n; i++)
      kpoll_arm_ent(&ents[i], &pwq, true);
    struct kpoll_ctx ctx = {ents, n};
    /* sched_wait_until_timeout's 0 means forever: map poll's <0 to it */
    uint32_t tmo = timeout_ms < 0 ? 0 : (uint32_t)timeout_ms;
    sched_wait_until_timeout(&pwq, kpoll_pred, &ctx, tmo);
    for (unsigned i = 0; i < n; i++)
      kpoll_arm_ent(&ents[i], &pwq, false);
    /* final pass: a producer may have flipped state racing the timeout */
    ready = 0;
    for (unsigned i = 0; i < n; i++) {
      ents[i].revents = kpoll_ent_revents(&ents[i]);
      if (ents[i].revents)
        ready++;
    }
  }
  return (long)ready;
}

static long sys_poll_common(struct moosk_pollfd *ufds, long nfds,
                            long timeout_ms) {
  if (nfds < 0 || nfds > MOOSK_KPOLL_MAX_ENTS)
    return MOOSK_EINVAL;
  /* nfds == 0 is a valid timeout-only sleep: the fds pointer may be NULL */
  long rc = nfds > 0 ? uvirt_check(ufds, (size_t)nfds * sizeof(*ufds)) : 0;
  if (rc)
    return rc;
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_ENOMEM;
  struct console *con = sched_con();

  struct moosk_kpoll_ent ents[MOOSK_KPOLL_MAX_ENTS];
  unsigned n = (unsigned)nfds;
  for (unsigned i = 0; i < n; i++) {
    struct moosk_kpoll_ent *e = &ents[i];
    long fd = ufds[i].fd;
    e->events = (unsigned)(uint16_t)ufds[i].events;
    e->revents = 0;
    e->f = NULL;
    e->con = NULL;
    if (fd == 0)
      e->kind = MOOSK_KPOLL_STDIN, e->con = con;
    else if (fd == 1 || fd == 2)
      e->kind = MOOSK_KPOLL_STDOUT;
    else {
      struct ufd *u = fd_get(fs, fd);
      if (!u)
        e->kind = MOOSK_KPOLL_BAD; /* linux-style: POLLNVAL, not an error */
      else
        e->kind = MOOSK_KPOLL_VFS, e->f = &u->f;
    }
  }

  long ready = moos_kpoll(ents, n, timeout_ms);
  if (ready < 0)
    return ready;
  for (unsigned i = 0; i < n; i++)
    ufds[i].revents = (int16_t)ents[i].revents;
  return ready;
}

/* poll(2)-ish: see sys_poll_common. timeout_ms < 0 waits forever */
static long sys_poll(struct moosk_pollfd *ufds, long nfds, long timeout_ms) {
  return sys_poll_common(ufds, nfds, timeout_ms);
}

/* ppoll(2)-ish: like poll, timeout as a timespec (NULL = forever). The
 * sigmask argument must be NULL — moosk has no signal infrastructure
 * yet, so a non-NULL sigmask is -MOOSK_ENOSYS rather than silently
 * ignored. */
static long sys_ppoll(struct moosk_pollfd *ufds, long nfds,
                      const struct moosk_timespec *uts, const void *sigmask) {
  if (sigmask)
    return MOOSK_ENOSYS;
  long timeout_ms = -1; /* NULL timespec: wait forever */
  if (uts) {
    long rc = uvirt_check(uts, sizeof(*uts));
    if (rc)
      return rc;
    int64_t sec = uts->tv_sec, nsec = uts->tv_nsec;
    if (nsec < 0 || nsec >= NSEC_PER_SEC)
      return MOOSK_EINVAL;
    if (sec < 0)
      return MOOSK_EINVAL;
    /* ceil to ms; saturate at "forever" on overflow */
    if (sec > (INT64_MAX - (MSEC_PER_SEC - 1)) / MSEC_PER_SEC)
      timeout_ms = -1;
    else
      timeout_ms = (long)(sec * MSEC_PER_SEC +
                          (nsec + (NSEC_PER_MSEC - 1)) / NSEC_PER_MSEC);
  }
  return sys_poll_common(ufds, nfds, timeout_ms);
}

#if MOOSK_CFG_DRIVERS_NET
/* socket fds (MOOSK_SYS_SOCKET..RECV, kernel/net-sock.cc): a socket is
 * an ordinary fd in the task table, so close/read/write/poll already work
 * on it; SEND/RECV are the socket-only, flag-carrying variants. */

/* resolve fd to a socket ufd: fd >= 3 (stdio is never a socket) and the
 * fd's file must be a socket */
static long sock_ufd(struct ufd **out, long fd) {
  long err;
  struct ufd *u = fd_ufd(fd, &err); /* fd 0-2 are stdio, never a socket */
  if (!u)
    return err;
  if (!net::net_sock_is(&u->f))
    return MOOSK_ENOTSOCK;
  *out = u;
  return 0;
}

static long sys_socket(long domain, long type, long proto) {
  if (domain != MOOSK_AF_INET || type != MOOSK_SOCK_STREAM ||
      (proto != 0 && proto != MOOSK_IPPROTO_TCP))
    return MOOSK_EINVAL;
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_ENOMEM;
  long fd = fd_alloc(fs);
  if (fd < 0)
    return fd;
  int rc = net::net_sock_create(&fs->fd[fd].f);
  if (rc) {
    fs->fd[fd].inuse = false;
    return rc;
  }
  return fd;
}

static long sys_bind(long fd, const struct moosk_sockaddr_in *uaddr) {
  if (uaddr->sin_family != MOOSK_AF_INET)
    return MOOSK_EAFNOSUPPORT;
  struct ufd *u;
  long rc = sock_ufd(&u, fd);
  if (rc)
    return rc;
  return net::net_sock_bind(&u->f, uaddr->sin_addr, uaddr->sin_port);
}

static long sys_listen(long fd, long backlog) {
  (void)backlog; /* smoltcp: one connection per listener */
  struct ufd *u;
  long rc = sock_ufd(&u, fd);
  if (rc)
    return rc;
  return net::net_sock_listen(&u->f);
}

/* accept consumes the listening fd (the engine listener socket becomes the
 * accepted connection) and returns a NEW fd for the connection */
static long sys_accept(long fd, struct moosk_sockaddr_in *upeer) {
  struct ufd *u;
  long rc = sock_ufd(&u, fd);
  if (rc)
    return rc;
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_ENOMEM;
  long nfd = fd_alloc(fs);
  if (nfd < 0)
    return nfd;
  uint32_t peer_ip = 0;
  uint16_t peer_port = 0;
  rc = net::net_sock_accept(&u->f, &fs->fd[nfd].f, &peer_ip, &peer_port);
  if (rc) {
    fs->fd[nfd].inuse = false;
    return rc;
  }
  if (upeer) {
    upeer->sin_family = MOOSK_AF_INET;
    upeer->sin_port = peer_port;
    upeer->sin_addr = peer_ip;
  }
  return nfd;
}

static long sys_connect(long fd, const struct moosk_sockaddr_in *uaddr) {
  if (uaddr->sin_family != MOOSK_AF_INET)
    return MOOSK_EAFNOSUPPORT;
  if (!uaddr->sin_port)
    return MOOSK_EINVAL;
  struct ufd *u;
  long rc = sock_ufd(&u, fd);
  if (rc)
    return rc;
  return net::net_sock_connect(&u->f, uaddr->sin_addr, uaddr->sin_port);
}

static long sys_send(long fd, const void *buf, size_t len, long flags) {
  if (flags)
    return MOOSK_EINVAL; /* no MSG_* support yet */
  long rc = uvirt_check(buf, len);
  if (rc)
    return rc;
  struct ufd *u;
  rc = sock_ufd(&u, fd);
  if (rc)
    return rc;
  return vfs_write(&u->f, buf, len, 0);
}

static long sys_recv(long fd, void *buf, size_t len, long flags) {
  if (flags)
    return MOOSK_EINVAL;
  long rc = uvirt_check(buf, len);
  if (rc)
    return rc;
  struct ufd *u;
  rc = sock_ufd(&u, fd);
  if (rc)
    return rc;
  return vfs_read(&u->f, buf, len, 0);
}
#endif /* MOOSK_CFG_DRIVERS_NET */

static long sys_time(void) { return (long)time_uptime_ms(); }

/* a user (ptr, len) pair as a strref (validated by ustr_check first) */
static moosk::strref user_str(long ptr, long len) {
  return moosk::strref((const char *)(uintptr_t)ptr, (unsigned)len);
}

long sys_call(long nr, long a0, long a1, long a2, long a3) {
  pr_dbg("syscall %ld (%lx %lx %lx %lx)\n", nr, a0, a1, a2, a3);
  switch (nr) {
  case MOOSK_SYS_WRITE:
    return sys_write(a0, (const char *)a1, (size_t)a2);
  case MOOSK_SYS_EXIT:
    task_do_exit((int)a0);
    __builtin_unreachable();
  case MOOSK_SYS_READ:
    return sys_read(a0, (char *)a1, (size_t)a2);
  /* path arguments are (ptr, len) and must be range-checked BEFORE
   * anything dereferences them (vfs_path_join reads the bytes) */
  case MOOSK_SYS_OPEN: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    return rc ? rc : sys_open(user_str(a0, a1), a2);
  }
  case MOOSK_SYS_CLOSE:
    return sys_close(a0);
  case MOOSK_SYS_SEEK:
    return sys_seek(a0, a1, a2);
  case MOOSK_SYS_READDIR:
    return sys_readdir(a0, (uint64_t *)a1, (char *)a2, (size_t)a3);
  case MOOSK_SYS_TRUNCATE:
    return sys_truncate(a0, a1);
  case MOOSK_SYS_MKDIR: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    return rc ? rc : sys_mkdir(user_str(a0, a1));
  }
  case MOOSK_SYS_UNLINK: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    return rc ? rc : sys_unlink(user_str(a0, a1));
  }
  case MOOSK_SYS_RENAME: {
    /* two (ptr, len) paths: a0/a1 = old, a2/a3 = new */
    long rc = ustr_check((const void *)a0, (size_t)a1);
    if (!rc)
      rc = ustr_check((const void *)a2, (size_t)a3);
    return rc ? rc : sys_rename(user_str(a0, a1), user_str(a2, a3));
  }
  case MOOSK_SYS_MMAP:
    return sys_mmap(a0, a1, a2, a3);
  case MOOSK_SYS_MUNMAP:
    return sys_munmap(a0, a1);
  case MOOSK_SYS_CHDIR: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    return rc ? rc : sys_chdir(user_str(a0, a1));
  }
  case MOOSK_SYS_GETCWD:
    return sys_getcwd((char *)a0, (size_t)a1);
  case MOOSK_SYS_FSTAT:
    return sys_fstat(a0, (struct moosk_stat *)a1);
  case MOOSK_SYS_STAT: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    return rc ? rc : sys_stat(user_str(a0, a1), (struct moosk_stat *)a2);
  }
  case MOOSK_SYS_POLL:
    return sys_poll((struct moosk_pollfd *)a0, a1, a2);
  case MOOSK_SYS_PPOLL:
    return sys_ppoll((struct moosk_pollfd *)a0, a1,
                     (const struct moosk_timespec *)a2, (const void *)a3);
  case MOOSK_SYS_TIME:
    return sys_time();
  case MOOSK_SYS_CONFIG_GET: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    if (!rc)
      rc = uvirt_check((char *)a2, (size_t)a3);
    if (rc)
      return rc;
    return cfg::rt_get(user_str(a0, a1), (char *)a2, (size_t)a3);
  }
  case MOOSK_SYS_CONFIG_SET: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    if (!rc)
      rc = ustr_check((const void *)a2, (size_t)a3);
    if (rc)
      return rc;
    return cfg::rt_set(user_str(a0, a1), user_str(a2, a3));
  }
  case MOOSK_SYS_ENV_GET: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    if (!rc)
      rc = uvirt_check((char *)a2, (size_t)a3);
    if (rc)
      return rc;
    moosk::strref v = task_env_get(sched_current(), user_str(a0, a1));
    if (!v.data())
      return MOOSK_ENOENT;
    if (v.size() > (size_t)a3)
      return MOOSK_ERANGE;
    memcpy((char *)a2, v.data(), v.size());
    return (long)v.size();
  }
  case MOOSK_SYS_ENV_SET: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    if (rc)
      return rc;
    /* A NULL or zero-length value means "remove the key". This has to be
     * decided BEFORE the value's range check: uvirt_check rejects NULL, so
     * checking first made env removal unreachable from a user task (it
     * worked from the shell, which calls task_env_set directly). */
    if (!a2 || !a3)
      return task_env_set(sched_current(), user_str(a0, a1), moosk::strref());
    rc = ustr_check((const void *)a2, (size_t)a3);
    if (rc)
      return rc;
    return task_env_set(sched_current(), user_str(a0, a1), user_str(a2, a3));
  }
  case MOOSK_SYS_ENV_LIST: {
    /* entries are [u16 key_len][u16 val_len][key][val]; no NULs anywhere */
    long rc = uvirt_check((const void *)a0, (size_t)a1);
    if (rc)
      return rc;
    struct task *t = sched_current();
    char *out = (char *)a0;
    size_t left = (size_t)a1, used = 0;
    for (unsigned i = 0; i < t->env.size(); i++) {
      moosk::strref k = t->env[i].key.ref(), v = t->env[i].val.ref();
      size_t n = 4 + k.size() + v.size();
      if (n > left)
        return MOOSK_ERANGE;
      out[used] = (char)(k.size() & 0xff);
      out[used + 1] = (char)(k.size() >> 8);
      out[used + 2] = (char)(v.size() & 0xff);
      out[used + 3] = (char)(v.size() >> 8);
      memcpy(out + used + 4, k.data(), k.size());
      memcpy(out + used + 4 + k.size(), v.data(), v.size());
      used += n;
      left -= n;
    }
    return (long)used;
  }
  case MOOSK_SYS_SPAWN: {
    /* a0/a1 = path (ptr, len); a2 = user argv array of strref pairs
     * (16 B each: ptr, u32 len, u32 pad); a3 = argc. Returns the new
     * task's id (> 0) or a negative errno. */
    long rc = ustr_check((const void *)a0, (size_t)a1);
    if (rc)
      return rc;
    if (a3 < 1 || a3 > SPAWN_ARGV_MAX)
      return MOOSK_E2BIG;
    rc = uvirt_check((const void *)a2, (size_t)a3 * sizeof(moosk::strref));
    if (rc)
      return rc;
    const moosk::strref *ua = (const moosk::strref *)a2;
    moosk::strref argv[SPAWN_ARGV_MAX];
    for (long i = 0; i < a3; i++) {
      rc = ustr_check(ua[i].data(), ua[i].size());
      if (rc)
        return rc;
      argv[i] = ua[i];
    }
    if (!(sched_current()->caps & MOOSK_CAP_SPAWN))
      return MOOSK_EPERM;
    struct task *t = NULL;
    rc = elf_run(user_str(a0, a1), (int)a3, argv, &t, NULL, NULL);
    /* elf_run creates the child held (wait=true), so the reaper cannot
     * free it before a waiter shows up and ->id is stable to read here */
    return rc ? rc : (long)t->id;
  }
  case MOOSK_SYS_WAIT:
    return sched_wait_task_id((uint64_t)a0);
  case MOOSK_SYS_FUTEX_WAIT: {
    /* a0 = user futex word, a1 = expected value, a2 = timeout_ms (0 =
     * forever); the word is only ever READ here, never written */
    long rc = uvirt_check((const void *)a0, sizeof(uint32_t));
    if (rc)
      return rc;
    return sched_futex_wait((volatile uint32_t *)a0, (uint32_t)a1,
                            (uint32_t)a2);
  }
  case MOOSK_SYS_FUTEX_WAKE: {
    long rc = uvirt_check((const void *)a0, sizeof(uint32_t));
    if (rc)
      return rc;
    return sched_futex_wake(sched_current()->aspace, (uintptr_t)a0, a1);
  }
  case MOOSK_SYS_THREAD_CREATE: {
    /* a0 = entry (user VA), a1 = arg (the entry's a0), a2 = top of a
     * caller-mmap'd user stack. The thread shares OUR address space;
     * futexes therefore work across threads. Returns the thread's task
     * id (> 0), joinable with exactly one MOOSK_SYS_WAIT. */
    long rc = uvirt_check((const void *)a0, 1); /* entry in user window */
    if (rc)
      return rc;
    uintptr_t top = (uintptr_t)a2;
    if ((top & hal::page_mask) ||
        uvirt_check((void *)(top - hal::page_size), hal::page_size))
      return MOOSK_EINVAL; /* misaligned or outside the user window */
    if (!(sched_current()->caps & MOOSK_CAP_THREAD))
      return MOOSK_EPERM;
    struct task *t =
        task_create_thread("thread", sched_current()->aspace, (uintptr_t)a0,
                           (uintptr_t)a1, top, true);
    /* born held (wait=true), so the reaper cannot free it before a
     * joiner shows up and ->id is stable to read here */
    return t ? (long)t->id : MOOSK_ENOMEM;
  }
  case MOOSK_SYS_SPAWN2: {
    /* a0/a1 = path (ptr, len); a2 = user moosk_spawn2_args {argv, argc,
     * src0, src1}. Like SPAWN, plus the caller's open fds src0/src1 are
     * duplicated into the child's fd table as child fds 3 and 4 (-1 =
     * none) — the moosk pipe pattern. Only files whose backend has a
     * dup op (pipes) qualify. */
    long rc = ustr_check((const void *)a0, (size_t)a1);
    if (rc)
      return rc;
    rc = uvirt_check((const void *)a2, sizeof(struct moosk_spawn2_args));
    if (rc)
      return rc;
    const struct moosk_spawn2_args *sa = (const struct moosk_spawn2_args *)a2;
    if (sa->argc < 1 || sa->argc > SPAWN_ARGV_MAX)
      return MOOSK_E2BIG;
    rc = uvirt_check((const void *)sa->argv,
                     (size_t)sa->argc * sizeof(moosk::strref));
    if (rc)
      return rc;
    const moosk::strref *ua = sa->argv;
    moosk::strref argv[SPAWN_ARGV_MAX];
    for (long i = 0; i < sa->argc; i++) {
      rc = ustr_check(ua[i].data(), ua[i].size());
      if (rc)
        return rc;
      argv[i] = ua[i];
    }
    if (!(sched_current()->caps & MOOSK_CAP_SPAWN))
      return MOOSK_EPERM;
    /* validate both source fds first, then dup (no partial state) */
    struct task_fs *fs = fs_init();
    if (!fs)
      return MOOSK_ENOMEM;
    long dup_fd[2] = {-1, -1};
    struct vfs_file dup_file[2] = {};
    for (int i = 0; i < 2; i++) {
      long src = i == 0 ? sa->src0 : sa->src1;
      if (src < 0)
        continue;
      struct ufd *u = fd_get(fs, src);
      if (!u || !u->f.ops || !u->f.ops->dup)
        return MOOSK_EINVAL; /* not an open, shareable file */
    }
    for (int i = 0; i < 2; i++) {
      long src = i == 0 ? sa->src0 : sa->src1;
      if (src < 0)
        continue;
      rc = fs->fd[src].f.ops->dup(&fs->fd[src].f, &dup_file[i]);
      if (rc) {
        for (int j = 0; j < i; j++) /* roll back earlier dups */
          if (dup_file[j].ops)
            vfs_close(&dup_file[j]);
        return rc;
      }
      dup_fd[i] = 3 + i; /* child fd number */
    }
    struct task *t = NULL;
    rc = elf_run(user_str(a0, a1), (int)sa->argc, argv, &t, dup_fd, dup_file);
    if (rc)
      for (int j = 0; j < 2; j++) /* load failed: release the dups */
        if (dup_file[j].ops)
          vfs_close(&dup_file[j]);
    return rc ? rc : (long)t->id;
  }
  case MOOSK_SYS_PIPE: {
    /* a0 = user long[2]: receives the read fd and the write fd */
    long rc = uvirt_check((const void *)a0, 2 * sizeof(long));
    if (rc)
      return rc;
    struct task_fs *fs = fs_init();
    if (!fs)
      return MOOSK_ENOMEM;
    long fr = fd_alloc(fs);
    if (fr < 0)
      return fr;
    long fw = fd_alloc(fs);
    if (fw < 0) {
      fs->fd[fr].inuse = false;
      return fw;
    }
    rc = pipe_create(&fs->fd[fr].f, &fs->fd[fw].f);
    if (rc) {
      fs->fd[fr].inuse = false;
      fs->fd[fw].inuse = false;
      return rc;
    }
    long *out = (long *)a0;
    out[0] = fr;
    out[1] = fw;
    return 0;
  }
  case MOOSK_SYS_CAP_GET:
    return (long)sched_current()->caps;
  case MOOSK_SYS_CAP_DROP: {
    /* irreversible: bits only ever go away (caps is a plain u64 that
     * only shrinks, so no lock is needed) */
    struct task *cur = sched_current();
    cur->caps &= ~(uint64_t)a0;
    return (long)cur->caps;
  }
#if MOOSK_CFG_DRIVERS_NET
  case MOOSK_SYS_SOCKET:
    return sys_socket(a0, a1, a2);
  case MOOSK_SYS_BIND: {
    long rc = uvirt_check((const void *)a1, sizeof(struct moosk_sockaddr_in));
    return rc ? rc : sys_bind(a0, (const struct moosk_sockaddr_in *)a1);
  }
  case MOOSK_SYS_LISTEN:
    return sys_listen(a0, a1);
  case MOOSK_SYS_ACCEPT: {
    long rc =
        a1 ? uvirt_check((void *)a1, sizeof(struct moosk_sockaddr_in)) : 0;
    return rc ? rc : sys_accept(a0, (struct moosk_sockaddr_in *)a1);
  }
  case MOOSK_SYS_CONNECT: {
    long rc = uvirt_check((const void *)a1, sizeof(struct moosk_sockaddr_in));
    return rc ? rc : sys_connect(a0, (const struct moosk_sockaddr_in *)a1);
  }
  case MOOSK_SYS_SEND:
    return sys_send(a0, (const void *)a1, (size_t)a2, a3);
  case MOOSK_SYS_RECV:
    return sys_recv(a0, (void *)a1, (size_t)a2, a3);
#else
  case MOOSK_SYS_SOCKET:
  case MOOSK_SYS_BIND:
  case MOOSK_SYS_LISTEN:
  case MOOSK_SYS_ACCEPT:
  case MOOSK_SYS_CONNECT:
  case MOOSK_SYS_SEND:
  case MOOSK_SYS_RECV:
    return MOOSK_ENODEV; /* built without the net driver */
#endif
  default:
    pr_err("moosk: unknown syscall %ld\n", nr);
    return MOOSK_ENOSYS;
  }
}

void sys_task_ctx_destroy(void *ctx) {
  struct task_fs *fs = (struct task_fs *)ctx;
  if (!fs)
    return;
  for (long i = 0; i < VFS_NOFILE; i++) /* may sleep (9p clunk) */
    if (fs->fd[i].inuse) {
      vfs_close(&fs->fd[i].f);
      fs->fd[i].inuse = false;
    }
  if (fs->cwd_node.ops) /* may sleep (9p clunk) */
    vfs_node_release(&fs->cwd_node);
  free(fs);
}

void task_do_exit(int code) {
  /* the fs ctx is also destroyed by task_die (kernel tasks exit there);
   * clear it here so the task_die hook sees NULL and stays idempotent */
  if (void *ctx = sched_ctx()) {
    sys_task_ctx_destroy(ctx);
    sched_set_ctx(NULL);
  }
  void *aspace = sched_aspace(); /* the task's user tables (may leak-free
                                  * only after the map is switched off) */
  /* Only the OWNER destroys the tables; if live threads still share
   * them, ownership was handed to one of them (sched_aspace_handoff)
   * and the last sharer destroys them on its own exit. */
  if (aspace && sched_current()->owns_aspace && !sched_aspace_handoff(aspace)) {
    hal::aspace_switch(NULL);
    hal::user_pages->release(aspace);
    hal::aspace_destroy(aspace);
  }
  sched_task_exit(code);
}

/* loader constants (kernel/elf.cc) */
uintptr_t task_uva_base(void) { return platform_user_base; }
uintptr_t task_uva_top(void) { return platform_user_base + platform_user_size; }
uintptr_t task_ustack_offset(void) { return USTACK_OFF; }
size_t task_ustack_pages(void) { return USTACK_PAGES; }
uintptr_t task_mmap_offset(void) { return MMAP_OFF; }
size_t task_mmap_max(void) { return MMAP_MAX; }
} /* namespace moos */
