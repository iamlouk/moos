/* Net stack dispatch layer: the TCP/IP engine (Ethernet/ARP/IPv4/ICMP/UDP/TCP)
 * is the Rust crate lib/net (smoltcp, C API in the cbindgen-generated
 * netrs.h); this file is the ops/dispatch layer on top of virtio-net
 * (kernel/drivers/virtio/vnet.cc): frame rx/tx ops + stats + loopback, a
 * background net task, and the `net` shell command.
 *
 * Locking: every moos_net_* call happens under a net_lock (sched_lock held,
 * irqs off, non-blocking — frames move through the ops below, never directly
 * to the device). Outgoing frames are queued (tx_pending); shell commands
 * and the net task flush them in task context (vnet_send may block for a tx
 * buffer) or non-blockingly inside wait preds (vnet_try_send). A shell op
 * waits with vnet_rx_wait on a pred that pumps the engine and checks its
 * condition — the same waitq the device isr wakes, so no separate wakeup
 * path exists. */
#include <stdbool.h>
#include <stdint.h>

#include "config.hh"

#if MOOSK_CFG_DRIVERS_NET

#include "netrs.h"

#include "console.hh"
#include "drivers/virtio/vnet.hh"
#include "hal.hh"
#include "moosk/moosk.hh" /* freestanding memcpy/memset, spinlock, guard */
#include "net.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "time.hh"
#include "util.hh"

namespace moos {
namespace net {

#define ETH_HDR_LEN 14
#define ETH_TYPE_OFF 12 /* ethertype field offset in the frame */
#define ETH_TYPE_IPV4 0x0800u
#define ETH_TYPE_ARP 0x0806u
#define IP_HDR_MIN 20
#define IP_PROTO_OFF 9 /* protocol field offset inside the IPv4 header */
#define IP_PROTO_ICMP 1
#define IP_PROTO_TCP 6
#define IP_PROTO_UDP 17
#define PORT_MAX 0xffffu /* valid TCP/UDP port range is 1..=PORT_MAX */

/* frames queued for the device (flushed after waits) / looped back to our
 * own mac */
#define NET_TX_PENDING cfg::net_tx_pending
#define NET_LB_PENDING cfg::net_lb_pending

/* runtime knobs (rt_table in kernel/config.cc), ms budgets; the defaults
 * come from the dhall `net` record */
long tcp_wait_ms = cfg::net_tcp_wait_ms;
long tcp_timeout_ms = cfg::net_tcp_timeout_ms;
long tcp_keepalive_ms = cfg::net_tcp_keepalive_ms;
long arp_ms = cfg::net_arp_ms;
long ping_ms = cfg::net_ping_ms;
long udp_ms = cfg::net_udp_ms;
long engine_max_wait_ms = cfg::net_engine_max_wait_ms;
long engine_idle_wait_ms = cfg::net_engine_idle_wait_ms;

static bool up;
static uint8_t mac[hal::virtio_net::VNET_MAC_LEN];
static uint32_t ip_addr, gw_addr; /* host byte order, 0 = unset */
static struct iface_stats stats;

/* Loopback-only progress generates no device isr, so a helper blocked in
 * vnet_rx_wait would never be woken by a frame queued to the lb ring —
 * every task-context pump+flush (tx_flush) kicks the rx waitq to close
 * that gap. */
static void net_rx_kick(void) { hal::virtio_net::vnet_rx_kick(); }

/* fixed-capacity ring of frames, shared by the two queues below: the lock
 * is NOT part of the ring (task-context flush pops with irqs on, pred
 * context holds sched_lock) — callers hold the ring's lock or irqs off */
struct frame_ring {
  uint8_t (*frames)[hal::virtio_net::VNET_FRAME_MAX];
  uint16_t *lens;
  unsigned cap, head, tail;

  bool empty() const { return head == tail; }
  bool full() const { return (head + 1) % cap == tail; }
  /* false when full (caller counts a drop) */
  bool push(const uint8_t *frame, uint32_t len) {
    if (full())
      return false;
    memcpy(frames[head], frame, len);
    lens[head] = (uint16_t)len;
    head = (head + 1) % cap;
    return true;
  }
  /* requeue at the head after a failed non-blocking send; false when the
   * ring is full (caller counts a drop) */
  bool push_head(const uint8_t *frame, uint16_t len) {
    unsigned prev = (head + cap - 1) % cap;
    if (prev == tail)
      return false;
    memcpy(frames[prev], frame, len);
    lens[prev] = len;
    head = prev;
    return true;
  }
  /* pop the oldest frame into out, truncated to out_cap; returns the
   * number of bytes copied (0 when empty) */
  unsigned pop(uint8_t *out, uint32_t out_cap) {
    if (empty())
      return 0;
    uint16_t l = lens[tail];
    unsigned n = l > out_cap ? out_cap : l;
    memcpy(out, frames[tail], n);
    tail = (tail + 1) % cap;
    return n;
  }
};

/* outgoing frames: tx goes to the device, lb is fed back into the rx path
 * (frames addressed to our own mac) */
static uint8_t tx_pending[NET_TX_PENDING][hal::virtio_net::VNET_FRAME_MAX];
static uint16_t tx_pending_len[NET_TX_PENDING];
static frame_ring tx_ring = {tx_pending, tx_pending_len, NET_TX_PENDING, 0, 0};
static moosk::spinlock txp_lock;

static uint8_t lb_pending[NET_LB_PENDING][hal::virtio_net::VNET_FRAME_MAX];
static uint16_t lb_pending_len[NET_LB_PENDING];
static frame_ring lb_ring = {lb_pending, lb_pending_len, NET_LB_PENDING, 0, 0};
static moosk::spinlock lb_lock;
/* set when a frame is queued to the lb ring (ops_tx_emit runs under
 * sched_lock and cannot wake there); task-context flushes turn it into
 * an rx-waitq kick so loopback-only progress wakes blocked helpers */
static bool lb_queued;

/* the Rust engine's panic shim (kernel.rs) — panics loudly via earlycon */
extern "C" void moos_net_kpanic(const uint8_t *msg, size_t len) {
  moos::panic("moos-net: %v", moosk::strarg{(const char *)msg, (unsigned)len});
}

/* sched_lock with the irq discipline (sched_lock is never held with irqs
 * enabled — lib/moosk/moosk.hh): irqs off while the lock is held. Member
 * destruction order is reverse declaration order, so the guard must be
 * declared AFTER the irq-restore member: g is released (irqs still off)
 * before irqs are restored. A ~net_lock() body restoring irqs would run
 * BEFORE ~guard() and re-enable irqs while sched_lock is still held — an
 * ISR on this hart (vnet_isr -> sched_wake_all -> sched_guard) would then
 * spin on a lock held by its own preempted context: silent self-deadlock. */
struct net_irq_restore {
  unsigned long ie;
  ~net_irq_restore() { hal::hal_irq_restore(ie); }
};
struct net_lock {
  net_irq_restore irq;
  moosk::guard<moosk::spinlock> g;
  net_lock() : irq{hal::hal_irq_save()}, g(&sched_lock) {}
};

static uint16_t get_be16(const void *p) {
  const uint8_t *b = (const uint8_t *)p;
  return (uint16_t)((b[0] << 8) | b[1]);
}

static bool mac_eq(const uint8_t *a, const uint8_t *b) {
  for (unsigned i = 0; i < hal::virtio_net::VNET_MAC_LEN; i++)
    if (a[i] != b[i])
      return false;
  return true;
}

/* per-protocol classification of one frame, for rx and tx alike (the
 * per-direction counters are picked by direction, so the logic exists
 * once). Packet/byte totals are NOT counted here: rx counts them at pop
 * (ops_rx_pop), tx at actual send (tx_flush*), and ops_tx_emit may queue
 * frames that are dropped before sending */
static void count_frame(const uint8_t *frame, uint32_t len, bool tx) {
  if (len < ETH_HDR_LEN)
    return;
  uint32_t *arp = tx ? &stats.arp_tx : &stats.arp_rx;
  uint32_t *ip = tx ? &stats.ip_tx : &stats.ip_rx;
  uint32_t *icmp = tx ? &stats.icmp_tx : &stats.icmp_rx;
  uint32_t *udp = tx ? &stats.udp_tx : &stats.udp_rx;
  uint32_t *tcp = tx ? &stats.tcp_tx : &stats.tcp_rx;
  uint16_t type = get_be16(frame + ETH_TYPE_OFF);
  if (type == ETH_TYPE_ARP) {
    (*arp)++;
    return;
  }
  if (type != ETH_TYPE_IPV4 || len < ETH_HDR_LEN + IP_HDR_MIN)
    return;
  (*ip)++;
  switch (frame[ETH_HDR_LEN + IP_PROTO_OFF]) {
  case IP_PROTO_ICMP:
    (*icmp)++;
    break;
  case IP_PROTO_UDP:
    (*udp)++;
    break;
  case IP_PROTO_TCP:
    (*tcp)++;
    break;
  }
}

static uint32_t ops_rx_pop(uint8_t *buf, uint32_t cap) {
  uint32_t n = 0;
  {
    moosk::guard<moosk::spinlock> g(&lb_lock);
    n = lb_ring.pop(buf, cap);
  }
  if (!n)
    n = hal::virtio_net::vnet_rx_pop(buf, cap);
  if (n) {
    stats.rx_pkts++;
    stats.rx_bytes += n;
    count_frame(buf, n, false);
  }
  return n;
}

static void ops_tx_emit(const uint8_t *frame, uint32_t len) {
  count_frame(frame, len, true);
  if (len > hal::virtio_net::VNET_FRAME_MAX) {
    stats.drops++;
    return;
  }
  bool loopback = len >= ETH_HDR_LEN && mac_eq(frame, mac);
  moosk::spinlock *lk = loopback ? &lb_lock : &txp_lock;
  frame_ring *r = loopback ? &lb_ring : &tx_ring;
  moosk::guard<moosk::spinlock> g(lk);
  if (!r->push(frame, len))
    stats.drops++;
  else if (loopback)
    lb_queued = true;
}

static uint64_t ops_now_ms(void) { return time_uptime_ms(); }

/* task ctx: may block in vnet_send until a tx buffer frees up. Runs with
 * irqs ENABLED (called outside net_lock), so the ring pop must be irq-safe:
 * moosk::spinlock does not mask interrupts, and the vnet ISR calls
 * sched_wake_all -> sched_lock — an ISR firing on this hart while we hold
 * txp_lock while another hart holds sched_lock and wants txp_lock is an
 * ABBA deadlock. Only the pop is protected; vnet_send may block and must
 * run with irqs on. */
static void tx_flush(void) {
  for (;;) {
    uint8_t frame[hal::virtio_net::VNET_FRAME_MAX];
    uint32_t len;
    {
      uint32_t ie = hal::hal_irq_save();
      {
        moosk::guard<moosk::spinlock> g(&txp_lock);
        len = tx_ring.pop(frame, sizeof(frame));
      }
      hal::hal_irq_restore(ie);
    }
    if (!len)
      break;
    stats.tx_pkts++;
    stats.tx_bytes += len;
    hal::virtio_net::vnet_send(frame, len);
  }
  /* task context only (never from a pred): loopback frames queued since
   * the last flush may have unblocked a helper waiting on the rx waitq
   * (loopback generates no device isr) */
  bool lb;
  {
    moosk::guard<moosk::spinlock> g(&lb_lock);
    lb = lb_queued;
    lb_queued = false;
  }
  if (lb)
    net_rx_kick();
}

/* pred ctx (sched_lock held, irqs off, must not block): non-blocking flush,
 * whatever could not be posted stays queued for the next round */
static void tx_flush_nb(void) {
  for (;;) {
    uint8_t frame[hal::virtio_net::VNET_FRAME_MAX];
    uint32_t len;
    {
      moosk::guard<moosk::spinlock> g(&txp_lock);
      len = tx_ring.pop(frame, sizeof(frame));
      if (!len)
        return;
    }
    if (hal::virtio_net::vnet_try_send(frame, len) != 0) {
      /* no free tx buffer: requeue at the head. push_head's full check
       * (prev != tail) is the correct one — we just popped a frame in a
       * sched_lock/irqs-off section, so the slot always fits; the old
       * `txp_head != txp_tail` check misread an EMPTY ring as full and
       * dropped the frame instead of requeueing it. */
      moosk::guard<moosk::spinlock> g(&txp_lock);
      if (!tx_ring.push_head(frame, (uint16_t)len))
        stats.drops++; /* ring full: drop */
      return;
    }
    stats.tx_pkts++;
    stats.tx_bytes += len;
  }
}

/*
 * Preds run under sched_lock (irqs off, non-blocking). net_pump_locked is the
 * one sanctioned pump+flush for that context — never sched_wake_* from a
 * pred (sched_lock is not recursive: that self-deadlocks the hart). */

void net_pump_locked(void) {
  moos_net_poll();
  tx_flush_nb();
  net_sock_notify_locked(); /* refresh socket-fd poll caches (sched_lock held)
                             */
}

/*
 * The shell ops pump the engine inside their own wait preds; the net task
 * covers the idle periods so timers (e.g. TCP retransmit) still fire. */

static bool net_task_pred(void *ctx) {
  (void)ctx;
  uint32_t flags = moos_net_poll();
  tx_flush_nb();
  return flags != 0;
}

static void net_task(struct task *t) {
  (void)t;
  for (;;) {
    uint32_t timeout = (uint32_t)engine_idle_wait_ms;
    {
      net_lock nl;
      uint32_t delay = moos_net_poll_delay_ms();
      uint32_t cap = (uint32_t)engine_max_wait_ms;
      if (delay != UINT32_MAX)
        timeout = delay > cap ? cap : (delay ? delay : 1);
    }
    /* the net task stays on vnet's rx_wq: the device isr wakes it; it then
     * pumps and tx_flush() broadcasts net_wq for the helper waiters */
    hal::virtio_net::vnet_rx_wait(net_task_pred, nullptr, timeout);
    tx_flush();
    net_sock_wake_pollers(); /* task ctx: a pump may have changed readiness */
  }
}

struct arp_wait_ctx {
  uint32_t ip;
  uint8_t mac[hal::virtio_net::VNET_MAC_LEN];
};

static bool arp_pred(void *ctx) {
  struct arp_wait_ctx *c = (struct arp_wait_ctx *)ctx;
  net_pump_locked();
  return moos_net_arp_lookup(c->ip, c->mac);
}

static bool ping_pred(void *ctx) {
  (void)ctx;
  net_pump_locked();
  return moos_net_ping_got(nullptr);
}

struct udp_wait_ctx {
  uint8_t buf[64];
  int n;
};

/* a real reply arrived on the client socket (not just our own request
 * looping back into the rx path) */
static bool udp_pred(void *ctx) {
  struct udp_wait_ctx *c = (struct udp_wait_ctx *)ctx;
  net_pump_locked();
  c->n = moos_net_udp_recv(c->buf, sizeof(c->buf));
  return c->n > 0;
}

struct tcp_wait_ctx {
  int handle;
};

/* recv waits straight into the caller's buffer (no intermediate copy, so
 * a short caller buffer can never truncate-and-lose engine data) */
struct tcp_recv_ctx {
  int handle;
  uint8_t *buf;
  uint32_t cap;
  int n;
};

/* stop waiting once the connection left SynSent (established or failed) */
static bool tcp_connect_pred(void *ctx) {
  struct tcp_wait_ctx *c = (struct tcp_wait_ctx *)ctx;
  net_pump_locked();
  int st = moos_net_tcp_state(c->handle);
  return st == NET_TCP_ESTABLISHED || st == NET_TCP_CLOSED ||
         st == NET_TCP_TIMEWAIT || st < 0;
}

/* stop waiting once data arrived (n > 0) or the socket is done (n < 0) */
static bool tcp_recv_pred(void *ctx) {
  struct tcp_recv_ctx *c = (struct tcp_recv_ctx *)ctx;
  net_pump_locked();
  c->n = moos_net_tcp_recv(c->handle, c->buf, c->cap);
  return c->n != 0;
}

/* stop waiting once the listener left Listen (the connection arrived — the
 * handshake + the peer's FIN can complete within one pump, so Established
 * alone is transient) or the socket died */
static bool tcp_accept_pred(void *ctx) {
  struct tcp_wait_ctx *c = (struct tcp_wait_ctx *)ctx;
  net_pump_locked();
  int st = moos_net_tcp_state(c->handle);
  return st < 0 || st == NET_TCP_CLOSED || st > NET_TCP_LISTEN;
}

struct tcp_send_ctx {
  int handle;
  const uint8_t *data;
  uint32_t len, sent;
};

/* queue as much of the payload as fits; done when all of it is queued —
 * or when the socket died (a dead connection never accepts the rest, so
 * waiting for the full payload would hang until the timeout) */
static bool tcp_send_pred(void *ctx) {
  struct tcp_send_ctx *c = (struct tcp_send_ctx *)ctx;
  net_pump_locked();
  if (c->sent < c->len) {
    int n = moos_net_tcp_send(c->handle, c->data + c->sent, c->len - c->sent);
    if (n > 0)
      c->sent += (uint32_t)n;
  }
  int st = moos_net_tcp_state(c->handle);
  return c->sent >= c->len || st < 0 || st == NET_TCP_CLOSED ||
         st == NET_TCP_TIMEWAIT;
}

/* Blocking TCP helpers for embedders outside the shell (the WASI socket
 * ops in kernel/wasm.cc). Same discipline as the shell ops: engine ops under
 * net_lock, waits via vnet_rx_wait (preds pump + flush), task-context
 * flush after. */
int net_tcp_connect_wait(uint32_t ip, uint16_t port, uint32_t timeout_ms) {
  if (!up)
    return -1;
  int h;
  {
    net_lock nl;
    h = moos_net_tcp_open(ip, port);
    moos_net_poll(); /* emit the SYN (or the ARP request for it) */
  }
  tx_flush();
  if (h < 0)
    return -1;
  struct tcp_wait_ctx c = {};
  c.handle = h;
  hal::virtio_net::vnet_rx_wait(tcp_connect_pred, &c, timeout_ms);
  tx_flush();
  int st;
  {
    net_lock nl;
    st = moos_net_tcp_state(h);
  }
  return st == NET_TCP_ESTABLISHED ? h : -1;
}

int net_tcp_listen(uint16_t port, bool echo) {
  if (!up)
    return -1;
  net_lock nl;
  return moos_net_tcp_listen(port, echo);
}

int net_tcp_accept_wait(int listen_handle, uint32_t timeout_ms) {
  if (!up)
    return -1;
  struct tcp_wait_ctx c = {};
  c.handle = listen_handle;
  hal::virtio_net::vnet_rx_wait(tcp_accept_pred, &c, timeout_ms);
  tx_flush();
  net_lock nl;
  return moos_net_tcp_accept(listen_handle);
}

int net_tcp_send_wait(int handle, const uint8_t *data, uint32_t len,
                      uint32_t timeout_ms) {
  if (!up || (len && !data))
    return -1;
  struct tcp_send_ctx c = {};
  c.handle = handle;
  c.data = data;
  c.len = len;
  if (len) {
    hal::virtio_net::vnet_rx_wait(tcp_send_pred, &c, timeout_ms);
    tx_flush();
  }
  return (int)c.sent;
}

int net_tcp_recv_wait(int handle, uint8_t *buf, uint32_t cap,
                      uint32_t timeout_ms) {
  if (!up || (cap && !buf))
    return -1;
  struct tcp_recv_ctx c = {};
  c.handle = handle;
  c.buf = buf;
  c.cap = cap;
  hal::virtio_net::vnet_rx_wait(tcp_recv_pred, &c, timeout_ms);
  tx_flush();
  return c.n; /* >0 bytes into buf, 0 = timeout, <0 = closed/bad handle */
}

int net_tcp_close(int handle) {
  if (!up)
    return -1;
  int rc;
  {
    net_lock nl;
    rc = moos_net_tcp_close(handle);
    moos_net_poll();
  }
  tx_flush();
  return rc;
}

int net_tcp_state(int handle) {
  if (!up)
    return -1;
  net_lock nl;
  return moos_net_tcp_state(handle);
}

bool net_parse_ipv4(moosk::strref s, uint32_t *out) {
  uint32_t ip = 0;
  for (int part = 0; part < 4; part++) {
    uint32_t v = 0;
    unsigned i = 0;
    while (i < s.size() && s.data()[i] >= '0' && s.data()[i] <= '9') {
      /* 4+ digits can never be <= 255; the cap also keeps v from wrapping
       * uint32 on absurd input (a wrapped value could pass the v > 255 check)
       */
      if (i >= 3)
        return false;
      v = v * 10 + (uint32_t)(s.data()[i] - '0');
      i++;
    }
    if (!i || v > 255)
      return false;
    ip = (ip << 8) | v;
    if (part < 3) {
      if (i >= s.size() || s.data()[i] != '.')
        return false;
      s = moosk::strref(s.data() + i + 1, s.size() - i - 1);
    } else if (i != s.size()) {
      return false;
    }
  }
  *out = ip;
  return true;
}

static void print_ip(struct console *con, uint32_t ip) {
  sh_printf(con, "%u.%u.%u.%u", (ip >> 24) & 0xff, (ip >> 16) & 0xff,
            (ip >> 8) & 0xff, ip & 0xff);
}

static void print_mac(struct console *con,
                      const uint8_t m[hal::virtio_net::VNET_MAC_LEN]) {
  sh_printf(con, "%02x:%02x:%02x:%02x:%02x:%02x", m[0], m[1], m[2], m[3], m[4],
            m[5]);
}

SHELL_CMD(
    "net",
    "net status/ops: net | addr <ip> [gw] | arp <ip> | ping <ip> [n] | "
    "udpecho <port> | udp <ip> <port> <text> | tcp connect <ip> <port> | "
    "tcp listen|echo <port> | tcp send|recv|close <h> | tcp",
    [](struct console *con, int argc, const moosk::strref *argv) {
      if (!up) {
        sh_printf(con, "moosk: net: no virtio-net device\n");
        return 0;
      }
      if (argc < 2) {
        sh_printf(con, "net: vnet0 %s mac ",
                  hal::virtio_net::vnet_link_up() ? "link-up" : "link-down");
        print_mac(con, mac);
        sh_printf(con, " ip ");
        print_ip(con, ip_addr);
        sh_printf(con, " gw ");
        print_ip(con, gw_addr);
        sh_printf(con, "\n");
        const struct iface_stats *s = &stats;
        sh_printf(con,
                  "net: stats rx %u tx %u bytes %u/%u arp %u/%u icmp %u/%u "
                  "udp %u/%u drops %u tcp %u/%u\n",
                  s->rx_pkts, s->tx_pkts, s->rx_bytes, s->tx_bytes, s->arp_rx,
                  s->arp_tx, s->icmp_rx, s->icmp_tx, s->udp_rx, s->udp_tx,
                  s->drops + hal::virtio_net::vnet_rx_drops(), s->tcp_rx,
                  s->tcp_tx);
        return 0;
      }
      if (argv[1] == "addr" && argc >= 3) {
        uint32_t ip;
        uint32_t gw = 0;
        if (!net_parse_ipv4(argv[2], &ip)) {
          sh_printf(con, "moosk: net: bad ip\n");
          return 0;
        }
        if (argc >= 4 && !net_parse_ipv4(argv[3], &gw)) {
          sh_printf(con, "moosk: net: bad gw\n");
          return 0;
        }
        ip_addr = ip;
        gw_addr = gw;
        {
          net_lock nl;
          int rc = moos_net_set_addr(ip, gw, 24);
          (void)rc;
          moos_net_poll(); /* consume the self-ARP seed */
        }
        tx_flush();
        sh_printf(con, "net: ip ");
        print_ip(con, ip_addr);
        sh_printf(con, " gw ");
        print_ip(con, gw_addr);
        sh_printf(con, "\n");
        return 0;
      }
      if (argv[1] == "arp" && argc >= 3) {
        uint32_t ip;
        if (!net_parse_ipv4(argv[2], &ip)) {
          sh_printf(con, "moosk: net: bad ip\n");
          return 0;
        }
        {
          net_lock nl;
          moos_net_arp_request(ip);
          moos_net_poll();
        }
        tx_flush();
        struct arp_wait_ctx c = {};
        c.ip = ip;
        bool ok = hal::virtio_net::vnet_rx_wait(arp_pred, &c, (uint32_t)arp_ms);
        tx_flush();
        sh_printf(con, "net: arp ");
        print_ip(con, ip);
        if (ok) {
          sh_printf(con, " is at ");
          print_mac(con, c.mac);
          sh_printf(con, "\n");
        } else {
          sh_printf(con, " timeout\n");
        }
        return 0;
      }
      if (argv[1] == "ping" && argc >= 3) {
        uint32_t ip;
        if (!net_parse_ipv4(argv[2], &ip)) {
          sh_printf(con, "moosk: net: bad ip\n");
          return 0;
        }
        uint32_t count = 1;
        if (argc >= 4)
          u32_parse(argv[3], &count);
        if (!count)
          count = 1;
        for (unsigned s = 1; s <= count; s++) {
          {
            net_lock nl;
            moos_net_ping_clear();
            moos_net_ping(ip, (uint16_t)s);
            moos_net_poll();
          }
          tx_flush();
          bool ok = hal::virtio_net::vnet_rx_wait(ping_pred, nullptr,
                                                  (uint32_t)ping_ms);
          tx_flush();
          sh_printf(con, "net: ping ");
          print_ip(con, ip);
          sh_printf(con, " seq %u %s\n", s, ok ? "reply ok" : "timeout");
        }
        return 0;
      }
      if (argv[1] == "udpecho" && argc >= 3) {
        uint32_t port;
        if (u32_parse(argv[2], &port) || !port || port > PORT_MAX) {
          sh_printf(con, "moosk: net: bad port\n");
          return 0;
        }
        int h;
        {
          net_lock nl;
          h = moos_net_udp_open((uint16_t)port, true);
        }
        if (h < 0)
          sh_printf(con, "moosk: net: handler table full\n");
        else
          sh_printf(con, "net: udp echo on %u\n", port);
        return 0;
      }
      if (argv[1] == "udp" && argc >= 5) {
        uint32_t ip;
        uint32_t port;
        if (!net_parse_ipv4(argv[2], &ip) || u32_parse(argv[3], &port) ||
            !port || port > PORT_MAX) {
          sh_printf(con, "moosk: net: bad addr/port\n");
          return 0;
        }
        uint32_t tlen = (uint32_t)argv[4].size();
        if (tlen > hal::virtio_net::VNET_FRAME_MAX)
          tlen = hal::virtio_net::VNET_FRAME_MAX;
        struct udp_wait_ctx c = {};
        int rc;
        {
          net_lock nl;
          rc = moos_net_udp_send(ip, (uint16_t)port,
                                 (const uint8_t *)argv[4].data(), tlen);
          moos_net_poll();
        }
        tx_flush();
        sh_printf(con, "net: udp tx %u bytes to ", (unsigned)(8 + tlen));
        print_ip(con, ip);
        sh_printf(con, ":%u ", port);
        if (rc)
          sh_printf(con, "send failed\n");
        else if (hal::virtio_net::vnet_rx_wait(udp_pred, &c,
                                               (uint32_t)udp_ms)) {
          tx_flush();
          sh_printf(con, "reply ok\n");
        } else {
          tx_flush();
          sh_printf(con, "no reply\n");
        }
        return 0;
      }
      if (argv[1] == "tcp") {
        if (argc == 2) {
          /* `net tcp` — list sockets (argv[2] must not be read at argc 2:
           * the shell passes no sentinel entry) */
          uint32_t n;
          {
            net_lock nl;
            n = moos_net_tcp_count();
          }
          sh_printf(con, "net: tcp sockets %u\n", n);
          for (int i = 0; i < MAX_TCP_SOCKETS; i++) {
            int st = net_tcp_state(i);
            if (st >= 0)
              sh_printf(con, "net: tcp %d state %d\n", i, st);
          }
          return 0;
        }
        if (argv[2] == "connect" && argc >= 5) {
          uint32_t ip;
          uint32_t port;
          if (!net_parse_ipv4(argv[3], &ip) || u32_parse(argv[4], &port) ||
              !port || port > PORT_MAX) {
            sh_printf(con, "moosk: net: bad addr/port\n");
            return 0;
          }
          int h =
              net_tcp_connect_wait(ip, (uint16_t)port, (uint32_t)tcp_wait_ms);
          if (h < 0) {
            sh_printf(con, "net: tcp connect ");
            print_ip(con, ip);
            sh_printf(con, ":%u failed\n", port);
            return 0;
          }
          sh_printf(con, "net: tcp %d connect ", h);
          print_ip(con, ip);
          sh_printf(con, ":%u established\n", port);
          return 0;
        }
        if ((argv[2] == "listen" || argv[2] == "echo") && argc >= 4) {
          uint32_t port;
          if (u32_parse(argv[3], &port) || !port || port > PORT_MAX) {
            sh_printf(con, "moosk: net: bad port\n");
            return 0;
          }
          bool echo = argv[2] == "echo";
          int h = net_tcp_listen((uint16_t)port, echo);
          if (h < 0)
            sh_printf(con, "moosk: net: tcp listen failed (no socket)\n");
          else
            sh_printf(con, "net: tcp %d %s %u\n", h, echo ? "echo" : "listen",
                      port);
          return 0;
        }
        if (argv[2] == "send" && argc >= 5) {
          uint32_t h32;
          if (u32_parse(argv[3], &h32)) {
            sh_printf(con, "moosk: net: bad handle\n");
            return 0;
          }
          int h = (int)h32;
          int n = net_tcp_send_wait(h, (const uint8_t *)argv[4].data(),
                                    (uint32_t)argv[4].size(),
                                    (uint32_t)tcp_wait_ms);
          if (n < 0)
            sh_printf(con, "net: tcp %d tx failed\n", h);
          else
            sh_printf(con, "net: tcp %d tx %d bytes\n", h, n);
          return 0;
        }
        if (argv[2] == "recv" && argc >= 4) {
          uint32_t h32;
          if (u32_parse(argv[3], &h32)) {
            sh_printf(con, "moosk: net: bad handle\n");
            return 0;
          }
          int h = (int)h32;
          uint8_t buf[cfg::net_recv_buf];
          int n = net_tcp_recv_wait(h, buf, sizeof(buf), (uint32_t)tcp_wait_ms);
          if (n > 0)
            sh_printf(con, "net: tcp %d rx %d bytes: %v\n", h, n,
                      moosk::strarg{(const char *)buf, (unsigned)n});
          else
            sh_printf(con, "net: tcp %d rx %s\n", h,
                      n < 0 ? "closed" : "timeout");
          return 0;
        }
        if (argv[2] == "close" && argc >= 4) {
          uint32_t h32;
          if (u32_parse(argv[3], &h32)) {
            sh_printf(con, "moosk: net: bad handle\n");
            return 0;
          }
          int h = (int)h32;
          int rc = net_tcp_close(h);
          sh_printf(con, "net: tcp %d %s\n", h,
                    rc == 0 ? "closed" : "bad handle");
          return 0;
        }
      }
      sh_printf(con, "moosk: net: unknown subcommand\n");
      return 0;
    });

/* TCP timeouts are runtime knobs (net.tcp_timeout_ms / net.tcp_keepalive_ms),
 * read by the Rust stack whenever it creates a socket: hand them over through
 * the ops table rather than copying the values anywhere. */
static uint32_t ops_tcp_timeout_ms(void) { return (uint32_t)tcp_timeout_ms; }
static uint32_t ops_tcp_keepalive_ms(void) {
  return (uint32_t)tcp_keepalive_ms;
}

int net_init(void) {
  if (!hal::virtio_net::vnet_up())
    return -1;
  hal::virtio_net::vnet_mac(mac);
  static const MoosNetOps ops = {
      .version = MOOS_NET_OPS_VERSION,
      .rx_pop = ops_rx_pop,
      .tx_emit = ops_tx_emit,
      .now_ms = ops_now_ms,
      .tcp_timeout_ms = ops_tcp_timeout_ms,
      .tcp_keepalive_ms = ops_tcp_keepalive_ms,
  };
  if (moos_net_init(&ops, mac) != 0)
    return -1;
  up = true;
  task_create("net", net_task);
  return 0;
}

bool net_up(void) { return up; }
void net_mac(uint8_t out[hal::virtio_net::VNET_MAC_LEN]) {
  memcpy(out, mac, hal::virtio_net::VNET_MAC_LEN);
}
bool net_addr(uint32_t *ipv4, uint32_t *gw) {
  *ipv4 = ip_addr;
  *gw = gw_addr;
  return up;
}
const struct iface_stats *net_stats(void) { return &stats; }

} /* namespace net */
} /* namespace moos */

#endif /* MOOSK_CFG_DRIVERS_NET */
