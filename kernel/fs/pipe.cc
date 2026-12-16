/* pipe: ring buffer + two waitqs, the console rx/tx pattern as a
 * file. All pipe state is guarded by sched_lock (irqs off) — the ops
 * are short memcpys, and blocking goes through sched_wait_until, so no
 * separate lock is needed (avoids lock-order issues with sleep_lock).
 *
 * End counts: rdfds/wrfds track open ends across BOTH tasks that share
 * them (SPAWN2 dup). read() returns 0 (EOF) when the buffer is empty
 * AND wrfds == 0; write() returns -MOOSK_EPIPE when rdfds == 0. */
#include <stdint.h>

#include "config.hh" /* cfg::fs_pipe_size */
#include "fs/pipe.hh"
#include "hal.hh"
#include "moosk/moosk.hh"
#include "moosk/syscall.hh" /* MOOSK_POLL* event bits */
#include "printk.hh"        /* panic */
#include "sched.hh"
#include "vfs.hh"
namespace moos {

static constexpr unsigned PIPE_SIZE = cfg::fs_pipe_size;

struct pipe {
  struct waitq rq, wq;           /* readers wait for data, writers for space */
  struct vfs_poll_link *pollers; /* poll(2) waiters, woken on any change */
  unsigned rdfds, wrfds;
  unsigned head, count; /* ring: data at [head .. head+count) mod SIZE */
  char buf[PIPE_SIZE];
};

/* vfs_file priv: which end this handle is */
struct pipe_end {
  struct pipe *p;
  bool wr;
};

struct pipe_wait {
  struct pipe *p;
  bool want_data; /* readers: data or EOF; writers: space or no readers */
};

static long pipe_read(struct vfs_file *f, void *buf, size_t len, uint64_t off);
static long pipe_write(struct vfs_file *f, const void *buf, size_t len,
                       uint64_t off);
static int pipe_fstat(struct vfs_file *f, struct vfs_stat *st);
static int pipe_close(struct vfs_file *f);
static int pipe_dup(struct vfs_file *f, struct vfs_file *out);
static unsigned pipe_poll(struct vfs_file *f, unsigned events);
static void pipe_poll_arm(struct vfs_file *f, struct vfs_poll_link *l);
static void pipe_poll_disarm(struct vfs_file *f, struct vfs_poll_link *l);
/* path/node-based ops never apply: pipe fds are created by PIPE, not
 * open()/lookup() — a pipe is not addressable by a path */
static int pipe_no_root(struct vfs_node *) { return MOOSK_ENOSYS; }
static int pipe_no_lookup_at(struct vfs_node *, moosk::strref,
                             struct vfs_node *) {
  return MOOSK_ENOSYS;
}
static int pipe_no_open(struct vfs_node *, uint32_t, struct vfs_file *) {
  return MOOSK_ENOSYS;
}
static int pipe_no_create(struct vfs_node *, moosk::strref, uint32_t,
                          struct vfs_file *) {
  return MOOSK_ENOSYS;
}
static int pipe_no_leaf(struct vfs_node *, moosk::strref) {
  return MOOSK_ENOSYS;
}
static int pipe_no_rename(struct vfs_node *, moosk::strref, struct vfs_node *,
                          moosk::strref) {
  return MOOSK_ENOSYS;
}
static int pipe_no_stat(struct vfs_node *, struct vfs_stat *) {
  return MOOSK_ENOSYS;
}
static int pipe_no_release(struct vfs_node *) { return MOOSK_ENOSYS; }
static long pipe_no_readdir(struct vfs_file *, uint64_t *, char *, size_t) {
  return MOOSK_ENOSYS;
}

static const struct vfs_ops pipe_ops = {
    .name = "pipe",
    .root = pipe_no_root,
    .lookup_at = pipe_no_lookup_at,
    .open = pipe_no_open,
    .create_at = pipe_no_create,
    .mkdir_at = pipe_no_leaf,
    .unlink_at = pipe_no_leaf,
    .rmdir_at = pipe_no_leaf,
    .rename_at = pipe_no_rename,
    .stat = pipe_no_stat,
    .release = pipe_no_release,
    .read = pipe_read,
    .write = pipe_write,
    .readdir = pipe_no_readdir,
    .fstat = pipe_fstat,
    .truncate = NULL, /* not a file: vfs_ftruncate reports EINVAL */
    .stream = true,   /* no byte offset: seek is ESPIPE */
    .close = pipe_close,
    .dup = pipe_dup,
    .poll = pipe_poll,
    .poll_arm = pipe_poll_arm,
    .poll_disarm = pipe_poll_disarm,
};

static bool pipe_pred(void *vctx) MOOSK_REQUIRES(sched_lock) {
  struct pipe_wait *w = (struct pipe_wait *)vctx;
  if (w->want_data)
    return w->p->count > 0 || w->p->wrfds == 0;
  return w->p->count < PIPE_SIZE || w->p->rdfds == 0;
}

/* block until the pipe is readable (data or EOF); irqs off in/out */
static void pipe_wait(struct pipe *p, bool want_data) {
  struct pipe_wait w = {p, want_data};
  sched_wait_until(want_data ? &p->rq : &p->wq, pipe_pred, &w);
}

/* wake every task parked on this pipe by poll(2); call with irqs off,
 * wherever the pipe state changes (data, space, end counts) */
static void wake_pollers(struct pipe *p) { sched_wake_pollers(p->pollers); }

/* poll(2) readiness of one pipe end, non-blocking. Read end: POLLIN on
 * data or EOF (all writers closed, which also gives POLLHUP). Write end:
 * POLLOUT on free space, POLLERR when no read end is open. */
static unsigned pipe_poll(struct vfs_file *f, unsigned events) {
  struct pipe_end *e = (struct pipe_end *)f->priv;
  /* save/restore, NOT disable/enable: poll runs from the poll syscall's
   * wait pred under sched_lock with irqs already off — a plain enable
   * here would re-open irqs inside that critical section */
  uint64_t ie = hal::hal_irq_save();
  hal::hal_irq_disable();
  struct pipe *p = e->p;
  unsigned revents = 0;
  if (!e->wr) {
    if ((events & MOOSK_POLLIN) && (p->count > 0 || p->wrfds == 0))
      revents |= MOOSK_POLLIN;
    if (p->wrfds == 0)
      revents |= MOOSK_POLLHUP;
  } else {
    if ((events & MOOSK_POLLOUT) && (p->count < PIPE_SIZE || p->rdfds == 0))
      revents |= MOOSK_POLLOUT;
    if (p->rdfds == 0)
      revents |= MOOSK_POLLERR;
  }
  hal::hal_irq_restore(ie);
  return revents;
}

/* register/remove a poller's waitq on the pipe (shared list ops in
 * vfs.cc; they take sched_lock themselves) */
static void pipe_poll_arm(struct vfs_file *f, struct vfs_poll_link *l) {
  struct pipe_end *e = (struct pipe_end *)f->priv;
  vfs_poll_link_push(&e->p->pollers, l);
}

static void pipe_poll_disarm(struct vfs_file *f, struct vfs_poll_link *l) {
  struct pipe_end *e = (struct pipe_end *)f->priv;
  vfs_poll_link_remove(&e->p->pollers, l);
}

static long pipe_read(struct vfs_file *f, void *buf, size_t len, uint64_t) {
  if (!len)
    return 0; /* a zero-byte read must not park on the waitq */
  struct pipe_end *e = (struct pipe_end *)f->priv;
  /* save/restore, not disable/enable: the wait needs irqs off, but a caller
   * that already had them off must not get them re-enabled on return */
  uint64_t ie = hal::hal_irq_save();
  pipe_wait(e->p, true);
  struct pipe *p = e->p;
  if (p->count == 0) { /* EOF: no writers left */
    hal::hal_irq_restore(ie);
    return 0;
  }
  size_t n = len < p->count ? len : p->count;
  char *out = (char *)buf;
  for (size_t i = 0; i < n; i++) {
    out[i] = p->buf[(p->head + i) % PIPE_SIZE];
  }
  p->head = (p->head + n) % PIPE_SIZE;
  p->count -= (unsigned)n;
  sched_wake_all(&p->wq); /* space may have appeared */
  wake_pollers(p);
  hal::hal_irq_restore(ie);
  return (long)n;
}

static long pipe_write(struct vfs_file *f, const void *buf, size_t len,
                       uint64_t) {
  if (!len)
    return 0; /* a zero-byte write never blocks and never reports EPIPE */
  struct pipe_end *e = (struct pipe_end *)f->priv;
  uint64_t ie = hal::hal_irq_save();
  struct pipe *p = e->p;
  if (p->rdfds == 0) {
    hal::hal_irq_restore(ie);
    return MOOSK_EPIPE;
  }
  pipe_wait(p, false);
  if (p->rdfds == 0) { /* readers vanished while we waited */
    hal::hal_irq_restore(ie);
    return MOOSK_EPIPE;
  }
  size_t space = PIPE_SIZE - p->count;
  size_t n = len < space ? len : space;
  const char *in = (const char *)buf;
  for (size_t i = 0; i < n; i++)
    p->buf[(p->head + p->count + i) % PIPE_SIZE] = in[i];
  p->count += (unsigned)n;
  sched_wake_all(&p->rq); /* data appeared */
  wake_pollers(p);
  hal::hal_irq_restore(ie);
  return (long)n;
}

static int pipe_fstat(struct vfs_file *f, struct vfs_stat *st) {
  struct pipe_end *e = (struct pipe_end *)f->priv;
  uint64_t ie = hal::hal_irq_save();
  st->size = e->p->count;
  st->mode = 0;
  hal::hal_irq_restore(ie);
  return 0;
}

static int pipe_close(struct vfs_file *f) {
  struct pipe_end *e = (struct pipe_end *)f->priv;
  uint64_t ie = hal::hal_irq_save();
  struct pipe *p = e->p;
  /* an end count can only fall for an end that is still open: a second
   * close of the same handle is a kernel bug, not a user error */
  if (e->wr ? !p->wrfds : !p->rdfds)
    panic("pipe: close of an already closed %s end (rdfds %u, wrfds %u)\n",
          e->wr ? "write" : "read", p->rdfds, p->wrfds);
  if (e->wr)
    p->wrfds--;
  else
    p->rdfds--;
  /* an end count hitting 0 changes the other side's wait condition
   * (EOF / EPIPE), so wake both queues and any pollers */
  sched_wake_all(&p->rq);
  sched_wake_all(&p->wq);
  wake_pollers(p);
  bool dead = p->rdfds == 0 && p->wrfds == 0;
  hal::hal_irq_restore(ie);
  delete e;
  if (dead)
    delete p;
  return 0;
}

static int pipe_dup(struct vfs_file *f, struct vfs_file *out) {
  struct pipe_end *e = (struct pipe_end *)f->priv;
  struct pipe_end *ne = new pipe_end();
  if (!ne)
    return MOOSK_ENOMEM;
  uint64_t ie = hal::hal_irq_save();
  if (e->wr)
    e->p->wrfds++;
  else
    e->p->rdfds++;
  hal::hal_irq_restore(ie);
  ne->p = e->p;
  ne->wr = e->wr;
  out->ops = &pipe_ops;
  out->priv = ne;
  out->access = f->access; /* the duplicate keeps the end's direction */
  return 0;
}

int pipe_create(struct vfs_file *r, struct vfs_file *w) {
  struct pipe *p = new pipe();
  if (!p)
    return MOOSK_ENOMEM;
  struct pipe_end *re = new pipe_end(), *we = new pipe_end();
  if (!re || !we) {
    delete re;
    delete we;
    delete p;
    return MOOSK_ENOMEM;
  }
  p->rdfds = 1;
  p->wrfds = 1;
  re->p = p;
  re->wr = false;
  we->p = p;
  we->wr = true;
  r->ops = &pipe_ops;
  r->priv = re;
  r->access = VFS_O_RDONLY;
  w->ops = &pipe_ops;
  w->priv = we;
  w->access = VFS_O_WRONLY;
  return 0;
}

} /* namespace moos */
