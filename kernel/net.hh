/* Net stack dispatch layer on top of virtio-net (kernel/drivers/virtio/vnet.cc
 * + the Rust engine lib/net, smoltcp). This header is the kernel-side ops
 * surface: a background net task pumps the engine, the `net` shell command
 * drives it. */
#ifndef NET_HH
#define NET_HH

#include <stdbool.h>
#include <stdint.h>

#include "moosk/moosk.hh" /* moosk::strref */
#include "vfs.hh"         /* struct vfs_file */

namespace moos {
namespace net {

/* runtime knobs (rt_table in kernel/config.cc), ms; the defaults come from
 * the dhall `net` record (see configs/schema.dhall) */
extern long tcp_wait_ms;      /* blocking TCP connect/send/recv waits */
extern long tcp_timeout_ms;   /* smoltcp socket timeout, 0 = never */
extern long tcp_keepalive_ms; /* smoltcp keep-alive interval, 0 = off */
extern long arp_ms;
extern long ping_ms;
extern long udp_ms;
extern long engine_max_wait_ms;  /* cap on one net-task timer wait */
extern long engine_idle_wait_ms; /* net-task wait with no engine timers */

struct iface_stats {
  uint32_t rx_pkts, tx_pkts, rx_bytes, tx_bytes;
  uint32_t arp_rx, arp_tx, ip_rx, ip_tx, icmp_rx, icmp_tx, udp_rx, udp_tx;
  uint32_t tcp_rx, tcp_tx;
  uint32_t drops; /* rx frames dropped (ring full) */
};

/* TCP states returned by moos_net_tcp_state (mirror lib/net's TcpState) */
#define NET_TCP_CLOSED 0
#define NET_TCP_LISTEN 1
#define NET_TCP_SYNSENT 2
#define NET_TCP_SYNRECEIVED 3
#define NET_TCP_ESTABLISHED 4
#define NET_TCP_FINWAIT1 5
#define NET_TCP_FINWAIT2 6
#define NET_TCP_CLOSEWAIT 7
#define NET_TCP_CLOSING 8
#define NET_TCP_LASTACK 9
#define NET_TCP_TIMEWAIT 10

int net_init(void); /* 0 = virtio-net device present, stack enabled */
bool net_up(void);
/* Pump the engine (moos_net_poll) + flush pending tx frames non-blockingly
 * (vnet_try_send). ONLY callable with sched_lock held — i.e. from inside
 * wait preds (sched_wait_until* runs preds under sched_lock, which is NOT
 * recursive: a pred must never call the sched_wake family, it pumps and
 * flushes directly instead). */
void net_pump_locked(void);
void net_mac(uint8_t out[6]);
bool net_addr(uint32_t *ipv4,
              uint32_t *gw); /* host byte order, false = unset */
const struct iface_stats *net_stats(void);
/* dotted-quad parse ("10.0.2.2" -> host byte order); false on bad input */
bool net_parse_ipv4(moosk::strref s, uint32_t *out);

/* Blocking TCP helpers for embedders outside the shell (kernel/wasm.cc's
 * WASI socket ops): same pump+flush discipline as the `net` shell ops, only
 * callable from task context (they may block in vnet_rx_wait). All handle-
 * returning ones give an engine handle >= 0 or a negative error;
 * net_tcp_send_wait/net_tcp_recv_wait give a byte count >= 0 (recv: 0 =
 * timeout, -1 = closed/bad handle) or a negative error. */
int net_tcp_connect_wait(uint32_t ip, uint16_t port, uint32_t timeout_ms);
int net_tcp_listen(uint16_t port, bool echo);
int net_tcp_accept_wait(int listen_handle, uint32_t timeout_ms);
int net_tcp_send_wait(int handle, const uint8_t *data, uint32_t len,
                      uint32_t timeout_ms);
int net_tcp_recv_wait(int handle, uint8_t *buf, uint32_t cap,
                      uint32_t timeout_ms);
int net_tcp_close(int handle);
int net_tcp_state(int handle);

/* User-space socket fds (MOOSK_SYS_SOCKET..RECV, kernel/net-sock.cc): a
 * TCP socket is an ordinary vfs_file in the task fd table, so read/write/
 * close/poll work on it like on any other fd. All helpers take the fd's
 * vfs_file and return 0 / an fd / a negative MOOSK_E*. */
int net_sock_create(struct vfs_file *out); /* fresh socket, no handle yet */
bool net_sock_is(const struct vfs_file *f);
int net_sock_bind(struct vfs_file *f, uint32_t addr, uint16_t port);
int net_sock_listen(struct vfs_file *f);
/* accept blocks until a connection arrives; the listening file is
 * consumed (the engine listener becomes the connection) and *out gets
 * the accepted connection's file. peer_ip/peer_port may be NULL. */
int net_sock_accept(struct vfs_file *listen_f, struct vfs_file *out,
                    uint32_t *peer_ip, uint16_t *peer_port);
int net_sock_connect(struct vfs_file *f, uint32_t ip, uint16_t port);
/* poll support: net_sock_notify_locked refreshes the cached readiness of
 * every live socket fd — call with sched_lock held after a pump (from
 * net_pump_locked); net_sock_wake_pollers wakes every armed poller — call
 * from task context (the net task loop, the fd's own ops). */
void net_sock_notify_locked(void);
void net_sock_wake_pollers(void);

} /* namespace net */
} /* namespace moos */

#endif /* NET_HH */
