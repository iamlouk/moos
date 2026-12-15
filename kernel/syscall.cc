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
#include "moosk/string.hh"
#include "moosk/syscall.hh"
#include "printk.hh"
#include "sched.hh"
#include "syscall.hh"
#include "time.hh"
#include "util.hh"
#include "vfs.hh"
namespace moos {

/* user VA layout: code from ELF p_vaddr (user.ld 0x50000000), stack top
 * at 0x60000000 (down), anonymous mmap from 0x70000000 (up) */
#ifdef MOOSK_HOSTED
/* host runner: the user window must be host-mmap-able with MAP_FIXED —
 * macOS arm64 only allows fixed mappings in the high user range, and
 * enforces W^X, so the window lives at 0x100000000000 (user/user.ld's
 * 0x50000000 base is not mappable on the host). Same layout as the real
 * window, just rebased: ELF at the base, stack 256 MiB up, mmap above that */
#define USER_VA_BASE 0x100000000000UL /* kernel/arch/host guest.ld */
#define USTACK_TOP (USER_VA_BASE + 0x10000000UL)
#define USTACK_PAGES 4
#define MMAP_BASE (USER_VA_BASE + 0x20000000UL)
#define MMAP_MAX 0x10000000UL
#else
#define USTACK_TOP 0x60000000UL
#define USTACK_PAGES 4
#define MMAP_BASE 0x70000000UL
#define MMAP_MAX 0x10000000UL

/* the user window: [USER_VA_BASE, USER_VA_TOP). The kernel's own 1:1
 * map is OUTSIDE it on every arch (rv64 kernel at 0x80200000+, arm64 at
 * 0x40200000 < USER_VA_BASE), so a pointer inside the window can never
 * alias kernel memory even though that map is shared into task spaces */
#define USER_VA_BASE 0x50000000UL /* user/user.ld */
#endif
#define USER_VA_TOP (MMAP_BASE + MMAP_MAX)

/* SPAWN argv cap: the kernel copies the user argv array into a stack
 * array of strref pairs (16 B each) before handing it to the loader */
#define SPAWN_ARGV_MAX 32

/* TRUST BOUNDARY: validate [p, p+len) against the user window before
 * the kernel dereferences a user pointer. Overflow-safe (len is checked
 * against the remaining window, not added to p). */
static long uvirt_check(const void *p, size_t len) {
#ifdef MOOSK_HOSTED
  /* host runner: the guest runs in-process in the same address space as the
   * hosted core, so there is no kernel/user boundary to enforce — every
   * host pointer is valid by construction */
  (void)p;
  (void)len;
  return 0;
#else
  uintptr_t a = (uintptr_t)p;
  if (a < USER_VA_BASE || a >= USER_VA_TOP || len > (size_t)(USER_VA_TOP - a))
    return MOOSK_EFAULT;
  return 0;
#endif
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
#ifdef MOOSK_HOSTED
  /* host runner: the task's anonymous mmaps live above its own load
   * base delta, not at the window's link base */
  fs->mmap_top = MMAP_BASE + (sched_current() ? sched_current()->uva_delta : 0);
#else
  fs->mmap_top = MMAP_BASE;
#endif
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
    return MOOSK_EINVAL; /* boot ctx: no cwd */
  return vfs_path_join(out, task_cwd(), name);
}

/* ---- fd helpers ---- */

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

/* ---- individual syscalls (a0..a3), negative errno on error ---- */

static long sys_write(long fd, const char *buf, size_t len) {
  long rc = uvirt_check(buf, len);
  if (rc)
    return rc;
  if (fd >= 0 && fd <= 2) { /* console stdio: the task's own console */
    struct console *con = sched_con();
    { /* whole buffer, not per char: a print region, see console.hh */
      moosk::guard<sleep_lock> g(&con->tx);
      for (size_t i = 0; i < len; i++)
        con_putc(con, buf[i]);
    }
    return (long)len;
  }
  struct task_fs *fs = fs_init();
  struct ufd *ufd = fs ? fd_get(fs, fd) : NULL;
  if (!ufd)
    return MOOSK_EBADF;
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
    for (size_t i = 0; i < len; i++)
      buf[i] = (char)con_getc(con);
    return (long)len;
  }
  if (fd == 1 || fd == 2)
    return MOOSK_EBADF;
  struct task_fs *fs = fs_init();
  struct ufd *ufd = fs ? fd_get(fs, fd) : NULL;
  if (!ufd)
    return MOOSK_EBADF;
  long n = vfs_read(&ufd->f, buf, len, ufd->pos);
  if (n > 0)
    ufd->pos += (uint64_t)n;
  return n;
}

static long sys_open(moosk::strref path, long flags) {
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_EINVAL;
  moosk::string abs;
  long n = task_path(abs, path);
  if (n < 0)
    return n;

  long fd = fd_alloc(fs);
  if (fd < 0)
    return fd;
  int rc = vfs_open(abs.ref(), (uint32_t)flags, &fs->fd[fd].f);
  if (rc) {
    fs->fd[fd].inuse = false;
    return rc;
  }
  return fd;
}

static long sys_close(long fd) {
  struct task_fs *fs = fs_init();
  struct ufd *ufd = fs ? fd_get(fs, fd) : NULL;
  if (!ufd)
    return MOOSK_EBADF;
  int rc = vfs_close(&ufd->f);
  ufd->inuse = false;
  return rc;
}

/* lseek(2)-ish: reposition the fd's offset (ufd->pos), which read/write
 * then consume. Returns the new offset (>= 0) or a negative errno. */
static long sys_seek(long fd, long off, long whence) {
  struct task_fs *fs = fs_init();
  struct ufd *ufd = fs ? fd_get(fs, fd) : NULL;
  if (!ufd)
    return MOOSK_EBADF;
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

/* readdir(2)-ish: one entry name per call; *cookie is the in/out cursor,
 * 0 starts the iteration. Returns the name length, 0 = end, -errno. */
static long sys_readdir(long fd, uint64_t *cookie, char *name, size_t cap) {
  long rc = uvirt_check(cookie, sizeof(*cookie));
  if (rc)
    return rc;
  rc = uvirt_check(name, cap);
  if (rc)
    return rc;
  struct task_fs *fs = fs_init();
  struct ufd *ufd = fs ? fd_get(fs, fd) : NULL;
  if (!ufd)
    return MOOSK_EBADF;
  return vfs_readdir(&ufd->f, cookie, name, cap);
}

static long sys_mkdir(moosk::strref path) {
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_EINVAL;
  moosk::string abs;
  long n = task_path(abs, path);
  if (n < 0)
    return n;
  return vfs_mkdir(abs.ref());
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
#ifdef MOOSK_HOSTED
  uintptr_t mmap_cap =
      MMAP_BASE + MMAP_MAX + (sched_current() ? sched_current()->uva_delta : 0);
#else
  uintptr_t mmap_cap = MMAP_BASE + MMAP_MAX;
#endif
  if (base + npages * hal::page_size > mmap_cap)
    return MOOSK_ENOMEM;

  int err = 0;
  size_t mapped = 0;
  for (size_t i = 0; i < npages; i++) {
#ifdef MOOSK_HOSTED
    /* host runner: the mmap window is real host address space — map the
     * page directly at the user VA (pa == va identity, zeroed by mmap) */
    void *page = hal::host_map_page(aspace, base + i * hal::page_size,
                                    MMU_PROT_R | MMU_PROT_W | MMU_PROT_USER);
    if (!page) {
      err = MOOSK_ENOMEM;
      break;
    }
#else
    void *page = mm_page_alloc();
    if (!page) {
      err = MOOSK_ENOMEM;
      break;
    }
    memset(page, 0, hal::page_size);
    int rc = hal::aspace_map(aspace, base + i * hal::page_size, (uintptr_t)page,
                             MMU_PROT_R | MMU_PROT_W | MMU_PROT_USER);
    if (rc) {
      mm_page_free(page);
      err = rc;
      break;
    }
#endif
    mapped++;
  }
  if (err) {
    /* roll back what THIS call mapped: a partial failure must not leak
     * physical pages or leave a half-mapped region behind */
    for (size_t j = 0; j < mapped; j++) {
      uintptr_t pa;
      if (!hal::aspace_unmap(aspace, base + j * hal::page_size, &pa))
        mm_page_free((void *)pa);
    }
    return err;
  }
  fs->mmap_top = base + npages * hal::page_size;
  return (long)base;
}

int task_chdir(moosk::strref path) {
  /* NO user-pointer check here: kernel tasks (the shell's cd) pass
   * kernel pointers legitimately. The syscall entry checks instead. */
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_EINVAL;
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
  int rc = vfs_lookup(abs.ref(), &node);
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
    return MOOSK_EINVAL;
  size_t n = fs->cwd.size();
  if (n > len)
    return MOOSK_ERANGE;
  memcpy(buf, fs->cwd.data(), n);
  return (long)n;
}

static long stat_copy(const struct vfs_stat *st, struct moosk_stat *ust) {
  if (!ust)
    return MOOSK_EINVAL;
  ust->size = st->size;
  ust->mode = st->mode;
  return 0;
}

static long sys_fstat(long fd, struct moosk_stat *ust) {
  long rc = uvirt_check(ust, sizeof(*ust));
  if (rc)
    return rc;
  struct task_fs *fs = fs_init();
  struct ufd *ufd = fs ? fd_get(fs, fd) : NULL;
  if (!ufd)
    return MOOSK_EBADF;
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
    return MOOSK_EINVAL;
  moosk::string abs;
  long n = task_path(abs, path);
  if (n < 0)
    return n;
  struct vfs_stat st;
  rc = vfs_stat(abs.ref(), &st);
  if (rc)
    return rc;
  return stat_copy(&st, ust);
}

/* ---- poll(2)/ppoll(2) ----
 *
 * Full poll over a user pollfd array: each fd's readiness is checked
 * through the vfs poll hook (or the console for stdio), and when nothing
 * is ready the task parks on ONE private waitq that every polled fd
 * wakes through its vfs_poll_link registration (armed under sched_lock,
 * so check+enqueue and the producers' wake cannot miss each other) — a
 * real block in sched_wait_until_timeout, no busy-wait loop. */

/* cap on polled fds per call: the kernel works on a stack copy */
#define POLL_MAX_FDS 64

enum poll_kind { POLL_K_VFS, POLL_K_STDIN, POLL_K_STDOUT, POLL_K_BAD };

struct poll_ent {
  enum poll_kind kind;
  unsigned events;           /* requested MOOSK_POLL* mask */
  unsigned revents;          /* ready mask, computed by poll_ent_revents */
  struct vfs_file *f;        /* POLL_K_VFS */
  struct console *con;       /* POLL_K_STDIN */
  struct vfs_poll_link link; /* one per entry: the same fd twice is fine */
};

static unsigned poll_ent_revents(struct poll_ent *e) {
  switch (e->kind) {
  case POLL_K_STDIN:
    /* PEEK only (rx_pending) — popping here would eat bytes meant for
     * another reader (the shell) sharing the console */
    if ((e->events & MOOSK_POLLIN) && con_rx_pending(e->con))
      return MOOSK_POLLIN;
    return 0;
  case POLL_K_STDOUT: /* console stdio is always writable */
    return (e->events & MOOSK_POLLOUT) ? MOOSK_POLLOUT : 0;
  case POLL_K_BAD:
    return MOOSK_POLLNVAL;
  case POLL_K_VFS:
  default:
    return vfs_poll(e->f, e->events);
  }
}

struct poll_ctx {
  struct poll_ent *ents;
  unsigned n;
};

/* combined pred for the multi-fd wait: recompute every entry's revents
 * (runs under sched_lock, irqs off) and report ready if any is nonzero */
static bool poll_pred(void *vctx) MOOSK_REQUIRES(sched_lock) {
  struct poll_ctx *c = (struct poll_ctx *)vctx;
  for (unsigned i = 0; i < c->n; i++) {
    c->ents[i].revents = poll_ent_revents(&c->ents[i]);
    if (c->ents[i].revents)
      return true;
  }
  return false;
}

/* arm/disarm entry i's poller link on its backend (no-op for stdio
 * stdout and bad fds) */
static void poll_arm_ent(struct poll_ent *e, struct waitq *pwq, bool arm) {
  e->link.wq = pwq;
  if (e->kind == POLL_K_STDIN) {
    if (arm)
      con_poll_arm(e->con, &e->link);
    else
      con_poll_disarm(e->con, &e->link);
  } else if (e->kind == POLL_K_VFS) {
    if (arm)
      vfs_poll_arm(e->f, &e->link);
    else
      vfs_poll_disarm(e->f, &e->link);
  }
}

static long sys_poll_common(struct moosk_pollfd *ufds, long nfds,
                            long timeout_ms) {
  if (nfds < 0 || nfds > POLL_MAX_FDS)
    return MOOSK_EINVAL;
  /* nfds == 0 is a valid timeout-only sleep: the fds pointer may be NULL */
  long rc = nfds > 0 ? uvirt_check(ufds, (size_t)nfds * sizeof(*ufds)) : 0;
  if (rc)
    return rc;
  struct task_fs *fs = fs_init();
  if (!fs)
    return MOOSK_ENOMEM;
  struct console *con = sched_con();

  /* copy the array in: a thread sharing our aspace could mutate it
   * under us, and revents are written back from this copy at the end */
  struct poll_ent ents[POLL_MAX_FDS];
  unsigned n = (unsigned)nfds;
  for (unsigned i = 0; i < n; i++) {
    struct poll_ent *e = &ents[i];
    long fd = ufds[i].fd;
    e->events = (unsigned)(uint16_t)ufds[i].events;
    e->revents = 0;
    e->f = NULL;
    e->con = NULL;
    if (fd == 0)
      e->kind = POLL_K_STDIN, e->con = con;
    else if (fd == 1 || fd == 2)
      e->kind = POLL_K_STDOUT;
    else {
      struct ufd *u = fd_get(fs, fd);
      if (!u)
        e->kind = POLL_K_BAD; /* linux-style: POLLNVAL, not an error */
      else
        e->kind = POLL_K_VFS, e->f = &u->f;
    }
  }

  unsigned ready = 0;
  for (unsigned i = 0; i < n; i++) {
    ents[i].revents = poll_ent_revents(&ents[i]);
    if (ents[i].revents)
      ready++;
  }
  if (!ready && timeout_ms != 0) { /* 0 = nonblocking: just the pass above */
    struct waitq pwq = {};         /* our single waitq, armed on every source */
    for (unsigned i = 0; i < n; i++)
      poll_arm_ent(&ents[i], &pwq, true);
    struct poll_ctx ctx = {ents, n};
    /* sched_wait_until_timeout's 0 means forever: map poll's <0 to it */
    uint32_t tmo = timeout_ms < 0 ? 0 : (uint32_t)timeout_ms;
    sched_wait_until_timeout(&pwq, poll_pred, &ctx, tmo);
    for (unsigned i = 0; i < n; i++)
      poll_arm_ent(&ents[i], &pwq, false);
    /* final pass: a producer may have flipped state racing the timeout */
    ready = 0;
    for (unsigned i = 0; i < n; i++) {
      ents[i].revents = poll_ent_revents(&ents[i]);
      if (ents[i].revents)
        ready++;
    }
  }
  for (unsigned i = 0; i < n; i++)
    ufds[i].revents = (int16_t)ents[i].revents;
  return (long)ready;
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
    if (nsec < 0 || nsec >= 1000000000)
      return MOOSK_EINVAL;
    if (sec < 0)
      return MOOSK_EINVAL;
    /* ceil to ms; saturate at "forever" on overflow */
    if (sec > (INT64_MAX - 999) / 1000)
      timeout_ms = -1;
    else
      timeout_ms = (long)(sec * 1000 + (nsec + 999999) / 1000000);
  }
  return sys_poll_common(ufds, nfds, timeout_ms);
}

static long sys_time(void) { return (long)time_uptime_ms(); }

/* a user (ptr, len) pair as a strref (validated by ustr_check first) */
static moosk::strref user_str(long ptr, long len) {
  return moosk::strref((const char *)(uintptr_t)ptr, (unsigned)len);
}

/* ---- dispatch ---- */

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
  case MOOSK_SYS_MKDIR: {
    long rc = ustr_check((const void *)a0, (size_t)a1);
    return rc ? rc : sys_mkdir(user_str(a0, a1));
  }
  case MOOSK_SYS_MMAP:
    return sys_mmap(a0, a1, a2, a3);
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
    if ((top & 15) || uvirt_check((void *)(top - 0x1000), 0x1000))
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
  default:
    pr_err("moosk: unknown syscall %ld\n", nr);
    return MOOSK_ENOSYS;
  }
}

/* ---- task exit / fault kill ---- */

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
    hal::aspace_destroy(aspace);
  }
  sched_task_exit(code);
}

/* loader constants (kernel/elf.cc) */
uintptr_t task_ustack_top(void) { return USTACK_TOP; }
size_t task_ustack_pages(void) { return USTACK_PAGES; }
uintptr_t task_uva_base(void) { return USER_VA_BASE; }
uintptr_t task_uva_top(void) { return USER_VA_TOP; }
} /* namespace moos */
