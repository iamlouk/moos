/* pipe: ring buffer + two waitqs, the console rx/tx pattern as a
 * file. All pipe state is guarded by sched_lock (irqs off) — the ops
 * are short memcpys, and blocking goes through sched_wait_until, so no
 * separate lock is needed (avoids lock-order issues with sleep_lock).
 *
 * End counts: rdfds/wrfds track open ends across BOTH tasks that share
 * them (SPAWN2 dup). read() returns 0 (EOF) when the buffer is empty
 * AND wrfds == 0; write() returns -MOOSK_EPIPE when rdfds == 0. */
#include <stdint.h>

#include "fs/pipe.hh"
#include "hal.hh"
#include "moosk/moosk.hh"
#include "sched.hh"
#include "vfs.hh"
namespace moos {

#define PIPE_SIZE 4096

struct pipe {
  struct waitq rq, wq; /* readers wait for data, writers for space */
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
/* path/node-based ops never apply: pipe fds are created by PIPE, not
 * open()/lookup() — a pipe is not addressable by a path */
static int pipe_no_path(moosk::strref) { return MOOSK_ENOSYS; }
static int pipe_no_lookup(moosk::strref, struct vfs_node *) {
  return MOOSK_ENOSYS;
}
static int pipe_no_open(struct vfs_node *, uint32_t, struct vfs_file *) {
  return MOOSK_ENOSYS;
}
static int pipe_no_create(moosk::strref, uint32_t, struct vfs_file *) {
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
    .lookup = pipe_no_lookup,
    .open = pipe_no_open,
    .create = pipe_no_create,
    .mkdir = pipe_no_path,
    .unlink = pipe_no_path,
    .rmdir = pipe_no_path,
    .stat = pipe_no_stat,
    .release = pipe_no_release,
    .read = pipe_read,
    .write = pipe_write,
    .readdir = pipe_no_readdir,
    .fstat = pipe_fstat,
    .close = pipe_close,
    .dup = pipe_dup,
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

static long pipe_read(struct vfs_file *f, void *buf, size_t len, uint64_t) {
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
  hal::hal_irq_restore(ie);
  return (long)n;
}

static long pipe_write(struct vfs_file *f, const void *buf, size_t len,
                       uint64_t) {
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
  if (e->wr)
    p->wrfds--;
  else
    p->rdfds--;
  /* an end count hitting 0 changes the other side's wait condition
   * (EOF / EPIPE), so wake both queues */
  sched_wake_all(&p->rq);
  sched_wake_all(&p->wq);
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
  w->ops = &pipe_ops;
  w->priv = we;
  return 0;
}

} /* namespace moos */
