/* User-space TCP socket fds (MOOSK_SYS_SOCKET..RECV, dispatched from
 * kernel/syscall.cc): a socket is an ordinary vfs_file in the per-task fd
 * table whose priv is a struct sock holding the engine TCP handle, so the
 * generic read/write/close/poll syscalls work on sockets (the same fd
 * integration wasm.cc uses for WASI socket fds). Sockets are per-task and
 * not dup-able (no dup op), so only the owning task ever polls them.
 *
 * Poll: sock_poll reads a cached {state, rx_pending} pair (pipe-style,
 * irq-save only — it runs from the poll pred with sched_lock held, where
 * the engine may not be re-entered). The cache is refreshed under
 * sched_lock by net_sock_notify_locked after every engine pump; pollers
 * are woken from task context by net_sock_wake_pollers (the net task loop
 * after each pump), which is safe because task-context kernel code runs
 * under the BKL and ISRs never touch the registry. */
#include <stdbool.h>
#include <stdint.h>

#include "config.hh"

#if MOOSK_CFG_DRIVERS_NET

#include "netrs.h"

#include "hal.hh"
#include "moosk/alloc.hh" /* calloc/free */
#include "moosk/moosk.hh"
#include "moosk/syscall.hh" /* MOOSK_POLL* bits */
#include "net.hh"
#include "sched.hh"
#include "vfs.hh"

namespace moos {
namespace net {

struct sock {
  struct sock *next; /* live-socket registry, guarded by sched_lock */
  int handle;        /* engine TCP handle, -1 = not connected/listening */
  uint32_t addr;     /* bound addr (host order), 0 = INADDR_ANY */
  uint16_t port;     /* bound port, 0 = unbound */
  bool listening;
  /* cached poll state, written under sched_lock by net_sock_notify_locked */
  int state;
  unsigned rx_pending;
  struct vfs_poll_link *pollers; /* poll(2) waiters, see vfs.hh */
};

static struct sock *g_socks;

/* sched_lock with the irq discipline of net.cc's net_lock: the guard is
 * declared AFTER the irq-restore member so members destroy in the right
 * order (unlock with irqs off, then restore) */
struct sock_irq_restore {
  unsigned long ie;
  ~sock_irq_restore() { hal::hal_irq_restore(ie); }
};
struct sock_lock {
  sock_irq_restore irq;
  moosk::guard<moosk::spinlock> g;
  sock_lock() : irq{hal::hal_irq_save()}, g(&sched_lock) {}
};

static long sock_read(struct vfs_file *f, void *buf, size_t len, uint64_t off);
static long sock_write(struct vfs_file *f, const void *buf, size_t len,
                       uint64_t off);
static int sock_fstat(struct vfs_file *f, struct vfs_stat *st);
static int sock_close(struct vfs_file *f);
static unsigned sock_poll(struct vfs_file *f, unsigned events);
static void sock_poll_arm(struct vfs_file *f, struct vfs_poll_link *l);
static void sock_poll_disarm(struct vfs_file *f, struct vfs_poll_link *l);
/* sockets are created by SOCKET, not by path ops: no fs surface */
static int sock_no_root(struct vfs_node *) { return MOOSK_ENOSYS; }
static int sock_no_lookup_at(struct vfs_node *, moosk::strref,
                             struct vfs_node *) {
  return MOOSK_ENOSYS;
}
static int sock_no_open(struct vfs_node *, uint32_t, struct vfs_file *) {
  return MOOSK_ENOSYS;
}
static int sock_no_create(moosk::strref, uint32_t, struct vfs_file *) {
  return MOOSK_ENOSYS;
}
static int sock_no_leaf(struct vfs_node *, moosk::strref) {
  return MOOSK_ENOSYS;
}
static int sock_no_rename(struct vfs_node *, moosk::strref, struct vfs_node *,
                          moosk::strref) {
  return MOOSK_ENOSYS;
}
static int sock_no_stat(struct vfs_node *, struct vfs_stat *) {
  return MOOSK_ENOSYS;
}
static int sock_no_release(struct vfs_node *) { return MOOSK_ENOSYS; }
static long sock_no_readdir(struct vfs_file *, uint64_t *, char *, size_t) {
  return MOOSK_ENOSYS;
}

static const struct vfs_ops sock_ops = {
    .name = "sock",
    .root = sock_no_root,
    .lookup_at = sock_no_lookup_at,
    .open = sock_no_open,
    .create = sock_no_create,
    .mkdir_at = sock_no_leaf,
    .unlink_at = sock_no_leaf,
    .rmdir_at = sock_no_leaf,
    .rename_at = sock_no_rename,
    .stat = sock_no_stat,
    .release = sock_no_release,
    .read = sock_read,
    .write = sock_write,
    .readdir = sock_no_readdir,
    .fstat = sock_fstat,
    .truncate = NULL, /* not a file: vfs_ftruncate reports ENOSYS */
    .close = sock_close,
    .dup = NULL, /* not shareable across SPAWN2 */
    .poll = sock_poll,
    .poll_arm = sock_poll_arm,
    .poll_disarm = sock_poll_disarm,
};

bool net_sock_is(const struct vfs_file *f) { return f->ops == &sock_ops; }

/* sched_lock already held (net_sock_accept's engine queries need it too) */
static void registry_push_locked(struct sock *s) {
  s->next = g_socks;
  g_socks = s;
}

static void registry_push(struct sock *s) {
  sock_lock lk;
  registry_push_locked(s);
}

static void registry_remove(struct sock *s) {
  sock_lock lk;
  struct sock **pp = &g_socks;
  while (*pp && *pp != s)
    pp = &(*pp)->next;
  if (*pp)
    *pp = s->next;
  s->next = NULL;
}

int net_sock_create(struct vfs_file *out) {
  if (!net_up())
    return MOOSK_ENODEV;
  struct sock *s = (struct sock *)calloc(1, sizeof(*s));
  if (!s)
    return MOOSK_ENOMEM;
  s->handle = -1;
  registry_push(s);
  out->ops = &sock_ops;
  out->priv = s;
  out->access = VFS_O_RDWR; /* a TCP socket is read and written */
  return 0;
}

int net_sock_bind(struct vfs_file *f, uint32_t addr, uint16_t port) {
  struct sock *s = (struct sock *)f->priv;
  if (s->handle >= 0 || s->port)
    return MOOSK_EINVAL; /* already bound/connected */
  if (!port)
    return MOOSK_EINVAL;
  if (addr) { /* INADDR_ANY (0) or exactly our own address */
    uint32_t ip, gw;
    net_addr(&ip, &gw);
    if (addr != ip)
      return MOOSK_EADDRNOTAVAIL;
  }
  s->addr = addr;
  s->port = port;
  return 0;
}

int net_sock_listen(struct vfs_file *f) {
  struct sock *s = (struct sock *)f->priv;
  if (!s->port || s->handle >= 0)
    return MOOSK_EINVAL; /* not bound, or already connected */
  int h = net_tcp_listen(s->port, false);
  if (h < 0)
    return MOOSK_EMFILE; /* no free engine socket */
  s->handle = h;
  s->listening = true;
  s->state = NET_TCP_LISTEN;
  return 0;
}

int net_sock_accept(struct vfs_file *listen_f, struct vfs_file *out,
                    uint32_t *peer_ip, uint16_t *peer_port) {
  struct sock *ls = (struct sock *)listen_f->priv;
  if (!ls->listening || ls->handle < 0)
    return MOOSK_EINVAL;
  int h = net_tcp_accept_wait(ls->handle, 0); /* 0 = wait forever */
  if (h < 0)
    return MOOSK_EIO; /* listener died while waiting */
  struct sock *s = (struct sock *)calloc(1, sizeof(*s));
  if (!s)
    return MOOSK_ENOMEM;
  s->handle = h;
  s->state = NET_TCP_ESTABLISHED;
  /* the engine listener socket became the accepted connection: the
   * listening fd is consumed (it stays open but inert) */
  ls->handle = -1;
  ls->listening = false;
  ls->state = NET_TCP_CLOSED;
  {
    sock_lock lk;
    uint32_t ip = 0;
    uint16_t port = 0;
    moos_net_tcp_peer(h, &ip, &port);
    int p = moos_net_tcp_recv_pending(h);
    s->rx_pending = p > 0 ? (unsigned)p : 0;
    registry_push_locked(s);
    if (peer_ip)
      *peer_ip = ip;
    if (peer_port)
      *peer_port = port;
  }
  out->ops = &sock_ops;
  out->priv = s;
  out->access = VFS_O_RDWR;
  return 0;
}

int net_sock_connect(struct vfs_file *f, uint32_t ip, uint16_t port) {
  struct sock *s = (struct sock *)f->priv;
  if (s->handle >= 0 || s->listening)
    return MOOSK_EINVAL; /* already connected/listening */
  int h = net_tcp_connect_wait(ip, port, (uint32_t)tcp_wait_ms);
  if (h < 0)
    return MOOSK_ETIMEDOUT;
  s->handle = h;
  s->state = NET_TCP_ESTABLISHED;
  return 0;
}

/* refresh every live socket's cached poll state; sched_lock held (called
 * from net_pump_locked, i.e. from wait preds — the engine may be used
 * directly here, but pollers must NOT be woken in this context) */
void net_sock_notify_locked(void) MOOSK_REQUIRES(sched_lock) {
  for (struct sock *s = g_socks; s; s = s->next) {
    if (s->handle < 0) {
      s->state = -1;
      s->rx_pending = 0;
      continue;
    }
    s->state = moos_net_tcp_state(s->handle);
    int p = moos_net_tcp_recv_pending(s->handle);
    s->rx_pending = p > 0 ? (unsigned)p : 0;
  }
}

/* wake every armed poller of every live socket; task context only (the
 * net task loop after a pump) — task-context kernel code is serialized by
 * the BKL and ISRs never mutate the registry, so the walk needs no lock */
void net_sock_wake_pollers(void) {
  uint64_t ie = hal::hal_irq_save();
  for (struct sock *s = g_socks; s; s = s->next)
    if (s->pollers)
      sched_wake_pollers(s->pollers);
  hal::hal_irq_restore(ie);
}

/* poll(2) readiness of a socket fd, non-blocking, from the cached state.
 * save/restore (not disable/enable): poll runs from the poll syscall's
 * wait pred under sched_lock with irqs already off. */
static unsigned sock_poll(struct vfs_file *f, unsigned events) {
  struct sock *s = (struct sock *)f->priv;
  uint64_t ie = hal::hal_irq_save();
  unsigned revents = 0;
  int st = s->state;
  if (s->handle >= 0) {
    bool dead = st == NET_TCP_CLOSED || st == NET_TCP_TIMEWAIT;
    if (st < 0)
      revents |= MOOSK_POLLERR;
    if ((events & MOOSK_POLLIN) &&
        (s->rx_pending > 0 || dead || (s->listening && st > NET_TCP_LISTEN)))
      revents |= MOOSK_POLLIN;
    if (dead)
      revents |= MOOSK_POLLHUP;
    if ((events & MOOSK_POLLOUT) && st == NET_TCP_ESTABLISHED)
      revents |= MOOSK_POLLOUT;
  }
  hal::hal_irq_restore(ie);
  return revents;
}

static void sock_poll_arm(struct vfs_file *f, struct vfs_poll_link *l) {
  struct sock *s = (struct sock *)f->priv;
  vfs_poll_link_push(&s->pollers, l);
}

static void sock_poll_disarm(struct vfs_file *f, struct vfs_poll_link *l) {
  struct sock *s = (struct sock *)f->priv;
  vfs_poll_link_remove(&s->pollers, l);
}

/* read(2) on a socket fd: block until data arrives; a dead peer is EOF */
static long sock_read(struct vfs_file *f, void *buf, size_t len, uint64_t) {
  struct sock *s = (struct sock *)f->priv;
  if (s->handle < 0)
    return MOOSK_ENOTCONN;
  if (!len)
    return 0;
  int n = net_tcp_recv_wait(s->handle, (uint8_t *)buf, (uint32_t)len, 0);
  return n > 0 ? (long)n : 0; /* the wait ends only on data or close */
}

static long sock_write(struct vfs_file *f, const void *buf, size_t len,
                       uint64_t) {
  struct sock *s = (struct sock *)f->priv;
  if (s->handle < 0)
    return MOOSK_ENOTCONN;
  if (!len)
    return 0;
  int n = net_tcp_send_wait(s->handle, (const uint8_t *)buf, (uint32_t)len, 0);
  /* the send pred also stops on a dead socket: 0 queued = EPIPE */
  return n > 0 ? (long)n : MOOSK_EPIPE;
}

static int sock_fstat(struct vfs_file *, struct vfs_stat *st) {
  st->size = 0;
  st->mode = 0;
  return 0;
}

static int sock_close(struct vfs_file *f) {
  struct sock *s = (struct sock *)f->priv;
  if (s->handle >= 0)
    net_tcp_close(s->handle);
  registry_remove(s);
  free(s);
  return 0;
}

} /* namespace net */
} /* namespace moos */

#endif /* MOOSK_CFG_DRIVERS_NET */
