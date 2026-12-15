/* Minimal net stack: Ethernet II + ARP + IPv4 + ICMP echo + UDP on top of
 * virtio-net (kernel/drivers/virtio/vnet.cc). No dedicated net task: the
 * driver isr queues raw frames, the stack processes them inside the waiters'
 * preds (vnet_rx_wait) or explicit pumps. RX processing may run under
 * sched_lock, so it never blocks — outgoing frames go to a pending ring
 * flushed in task context. */
#include <stdbool.h>
#include <stdint.h>

#include "config.hh"

#if MOOSK_CFG_DRIVERS_NET

#include "console.hh"
#include "drivers/virtio/vnet.hh"
#include "moosk/moosk.hh" /* freestanding memcpy/memset */
#include "net.hh"
#include "sched.hh"
#include "shell.hh"
#include "util.hh"

namespace moos {
namespace net {

#define ETH_HDR_LEN 14
#define ETH_TYPE_IPV4 0x0800u
#define ETH_TYPE_ARP 0x0806u

#define ARP_HLEN_ETH 6
#define ARP_PLEN_IPV4 4
#define ARP_OP_REQUEST 1
#define ARP_OP_REPLY 2
#define NET_ARP_CACHE 8

#define IP_PROTO_ICMP 1
#define IP_PROTO_UDP 17
#define IP_HDR_MIN 20
#define IP_TTL 64

#define ICMP_TYPE_ECHO_REPLY 0
#define ICMP_TYPE_ECHO_REQUEST 8
#define ICMP_ECHO_ID 0x6d6fu /* 'mo' */

#define UDP_HDR_LEN 8
#define NET_UDP_HANDLERS 4
#define NET_UDP_SRC_PORT 49152u

#define NET_TX_PENDING                                                         \
  8 /* frames queued by rx processing, flushed in task ctx */
#define NET_ARP_TIMEOUT_MS 2000
#define NET_PING_TIMEOUT_MS 2000
#define NET_UDP_TIMEOUT_MS 1000

struct eth_hdr {
  uint8_t dst[6];
  uint8_t src[6];
  uint16_t type;
} __attribute__((packed));

struct arp_pkt {
  uint16_t htype, ptype;
  uint8_t hlen, plen;
  uint16_t op;
  uint8_t sha[6];
  uint32_t spa;
  uint8_t tha[6];
  uint32_t tpa;
} __attribute__((packed));

struct ip_hdr {
  uint8_t ver_ihl;
  uint8_t tos;
  uint16_t tot_len;
  uint16_t id;
  uint16_t frag;
  uint8_t ttl;
  uint8_t proto;
  uint16_t csum;
  uint32_t src, dst;
} __attribute__((packed));

struct icmp_echo {
  uint8_t type, code;
  uint16_t csum;
  uint16_t id, seq;
} __attribute__((packed));

struct udp_hdr {
  uint16_t src, dst, len, csum;
} __attribute__((packed));

static bool up;
static uint8_t mac[6];
static uint32_t ip_addr, gw_addr; /* host byte order, 0 = unset */
static struct iface_stats stats;

struct arp_ent {
  uint32_t ip;
  uint8_t mac[6];
  bool used;
};
static struct arp_ent arp_cache[NET_ARP_CACHE];

/* udp dispatch table (ops-driven): port -> handler */
struct udp_handler {
  uint16_t port;
  void (*fn)(uint32_t src_ip, uint16_t src_port, uint16_t dst_port,
             const uint8_t *payload, uint16_t len);
};
static struct udp_handler udp_handlers[NET_UDP_HANDLERS];

static uint8_t tx_pending[NET_TX_PENDING][hal::virtio_net::VNET_FRAME_MAX];
static uint16_t tx_pending_len[NET_TX_PENDING];
static unsigned txp_head, txp_tail;
static moosk::spinlock txp_lock;

static bool ping_got;

static void icmp_input(const uint8_t *frame, uint32_t len, uint32_t ihl);
static void udp_input(const uint8_t *frame, uint32_t ihl);
static void print_ip(struct console *con, uint32_t ip);
static void print_mac(struct console *con, const uint8_t m[6]);

/* ---- byte order / checksum helpers ---- */

static uint16_t get_be16(const void *p) {
  const uint8_t *b = (const uint8_t *)p;
  return (uint16_t)((b[0] << 8) | b[1]);
}
static uint32_t get_be32(const void *p) {
  const uint8_t *b = (const uint8_t *)p;
  return ((uint32_t)b[0] << 24) | ((uint32_t)b[1] << 16) |
         ((uint32_t)b[2] << 8) | b[3];
}
static void put_be16(void *p, uint16_t v) {
  uint8_t *b = (uint8_t *)p;
  b[0] = (uint8_t)(v >> 8);
  b[1] = (uint8_t)v;
}
static void put_be32(void *p, uint32_t v) {
  uint8_t *b = (uint8_t *)p;
  b[0] = (uint8_t)(v >> 24);
  b[1] = (uint8_t)(v >> 16);
  b[2] = (uint8_t)(v >> 8);
  b[3] = (uint8_t)v;
}

static uint16_t csum(const void *data, uint32_t len, uint32_t sum) {
  const uint8_t *p = (const uint8_t *)data;
  while (len > 1) {
    sum += (uint32_t)((p[0] << 8) | p[1]);
    p += 2;
    len -= 2;
  }
  if (len)
    sum += (uint32_t)p[0] << 8;
  while (sum >> 16)
    sum = (sum & 0xffffu) + (sum >> 16);
  return (uint16_t)sum;
}

/* ---- tx ---- */

static int net_send_frame(const uint8_t *frame, uint32_t len) {
  stats.tx_pkts++;
  stats.tx_bytes += len;
  return hal::virtio_net::vnet_send(frame, len);
}

static void tx_queue(const uint8_t *frame, uint32_t len) {
  moosk::guard<moosk::spinlock> g(&txp_lock);
  unsigned next = (txp_head + 1) % NET_TX_PENDING;
  if (next == txp_tail) {
    stats.drops++;
    return;
  }
  if (len > hal::virtio_net::VNET_FRAME_MAX)
    len = hal::virtio_net::VNET_FRAME_MAX;
  memcpy(tx_pending[txp_head], frame, len);
  tx_pending_len[txp_head] = (uint16_t)len;
  txp_head = next;
}

static void tx_flush(void) {
  for (;;) {
    const uint8_t *frame;
    uint16_t len;
    {
      moosk::guard<moosk::spinlock> g(&txp_lock);
      if (txp_head == txp_tail)
        return;
      frame = tx_pending[txp_tail];
      len = tx_pending_len[txp_tail];
      txp_tail = (txp_tail + 1) % NET_TX_PENDING;
    }
    net_send_frame(frame, len);
  }
}

/* ---- ARP ---- */

static void arp_cache_add(uint32_t ip, const uint8_t sha[6]) {
  unsigned slot = NET_ARP_CACHE; /* first free slot, if any */
  for (unsigned i = 0; i < NET_ARP_CACHE; i++) {
    if (arp_cache[i].used && arp_cache[i].ip == ip) {
      memcpy(arp_cache[i].mac, sha, 6);
      return;
    }
    if (!arp_cache[i].used && slot == NET_ARP_CACHE)
      slot = i;
  }
  if (slot == NET_ARP_CACHE)
    slot = 0; /* full: overwrite slot 0 */
  arp_cache[slot].ip = ip;
  memcpy(arp_cache[slot].mac, sha, 6);
  arp_cache[slot].used = true;
}

static bool arp_lookup(uint32_t ip, uint8_t out[6]) {
  for (unsigned i = 0; i < NET_ARP_CACHE; i++)
    if (arp_cache[i].used && arp_cache[i].ip == ip) {
      memcpy(out, arp_cache[i].mac, 6);
      return true;
    }
  return false;
}

static void arp_build(uint8_t *frame, uint16_t op, const uint8_t tha[6],
                      uint32_t tpa) {
  struct eth_hdr *eth = (struct eth_hdr *)frame;
  struct arp_pkt *arp = (struct arp_pkt *)(frame + ETH_HDR_LEN);
  memcpy(eth->dst, tha, 6);
  memcpy(eth->src, mac, 6);
  put_be16(&eth->type, ETH_TYPE_ARP);
  put_be16(&arp->htype, 1);
  put_be16(&arp->ptype, ETH_TYPE_IPV4);
  arp->hlen = ARP_HLEN_ETH;
  arp->plen = ARP_PLEN_IPV4;
  put_be16(&arp->op, op);
  memcpy(arp->sha, mac, 6);
  put_be32(&arp->spa, ip_addr);
  memcpy(arp->tha, tha, 6);
  put_be32(&arp->tpa, tpa);
}

static void arp_input(const uint8_t *frame, uint32_t len) {
  if (len < ETH_HDR_LEN + sizeof(struct arp_pkt))
    return;
  const struct arp_pkt *arp = (const struct arp_pkt *)(frame + ETH_HDR_LEN);
  if (get_be16(&arp->htype) != 1 || get_be16(&arp->ptype) != ETH_TYPE_IPV4 ||
      arp->hlen != ARP_HLEN_ETH || arp->plen != ARP_PLEN_IPV4)
    return;
  stats.arp_rx++;
  uint32_t spa = get_be32(&arp->spa);
  arp_cache_add(spa, arp->sha);
  if (get_be16(&arp->op) == ARP_OP_REQUEST && get_be32(&arp->tpa) == ip_addr) {
    uint8_t out[ETH_HDR_LEN + sizeof(struct arp_pkt)];
    arp_build(out, ARP_OP_REPLY, arp->sha, spa);
    stats.arp_tx++;
    tx_queue(out, sizeof(out));
  }
}

/* ---- IPv4 / ICMP / UDP ---- */

static void ipv4_input(const uint8_t *frame, uint32_t len) {
  if (len < ETH_HDR_LEN + IP_HDR_MIN)
    return;
  const struct ip_hdr *ip = (const struct ip_hdr *)(frame + ETH_HDR_LEN);
  if ((ip->ver_ihl >> 4) != 4)
    return;
  uint32_t ihl = (uint32_t)(ip->ver_ihl & 0xf) * 4;
  if (ihl < IP_HDR_MIN || ETH_HDR_LEN + ihl > len)
    return;
  uint16_t tot = get_be16(&ip->tot_len);
  if (tot < ihl || ETH_HDR_LEN + tot > len)
    return;
  if (csum(ip, ihl, 0) != 0xffffu)
    return; /* bad header checksum */
  if (get_be32(&ip->dst) != ip_addr)
    return;
  stats.ip_rx++;
  if (ip->proto == IP_PROTO_ICMP && tot >= ihl + sizeof(struct icmp_echo))
    icmp_input(frame, len, ihl);
  else if (ip->proto == IP_PROTO_UDP && tot >= ihl + UDP_HDR_LEN)
    udp_input(frame, ihl);
}

static void icmp_input(const uint8_t *frame, uint32_t len, uint32_t ihl) {
  const struct ip_hdr *ip = (const struct ip_hdr *)(frame + ETH_HDR_LEN);
  const struct icmp_echo *icmp =
      (const struct icmp_echo *)(frame + ETH_HDR_LEN + ihl);
  stats.icmp_rx++;
  if (icmp->type == ICMP_TYPE_ECHO_REPLY &&
      get_be16(&icmp->id) == ICMP_ECHO_ID) {
    ping_got = true;
    return;
  }
  if (icmp->type != ICMP_TYPE_ECHO_REQUEST)
    return;
  /* reply: same frame with eth+ip src/dst swapped, type 0, fresh csums */
  uint8_t out[hal::virtio_net::VNET_FRAME_MAX];
  if (len > sizeof(out))
    return;
  memcpy(out, frame, len);
  struct eth_hdr *eth = (struct eth_hdr *)out;
  struct ip_hdr *oip = (struct ip_hdr *)(out + ETH_HDR_LEN);
  struct icmp_echo *oicmp = (struct icmp_echo *)(out + ETH_HDR_LEN + ihl);
  uint8_t tmp6[6];
  memcpy(tmp6, eth->dst, 6);
  memcpy(eth->dst, eth->src, 6);
  memcpy(eth->src, tmp6, 6);
  uint32_t tmp4 = get_be32(&ip->src);
  put_be32(&oip->src, get_be32(&ip->dst));
  put_be32(&oip->dst, tmp4);
  oicmp->type = ICMP_TYPE_ECHO_REPLY;
  oicmp->csum = 0;
  put_be16(&oicmp->csum,
           (uint16_t)~csum(oicmp, get_be16(&ip->tot_len) - ihl, 0));
  oip->csum = 0;
  put_be16(&oip->csum, (uint16_t)~csum(oip, ihl, 0));
  stats.icmp_tx++;
  tx_queue(out, len);
}

static void udp_input(const uint8_t *frame, uint32_t ihl) {
  const struct ip_hdr *ip = (const struct ip_hdr *)(frame + ETH_HDR_LEN);
  const struct udp_hdr *udp =
      (const struct udp_hdr *)(frame + ETH_HDR_LEN + ihl);
  uint16_t dport = get_be16(&udp->dst);
  uint16_t ulen = get_be16(&udp->len);
  if (ulen < UDP_HDR_LEN)
    return;
  stats.udp_rx++;
  for (unsigned i = 0; i < NET_UDP_HANDLERS; i++)
    if (udp_handlers[i].fn && udp_handlers[i].port == dport) {
      udp_handlers[i].fn(get_be32(&ip->src), get_be16(&udp->src), dport,
                         (const uint8_t *)udp + UDP_HDR_LEN,
                         (uint16_t)(ulen - UDP_HDR_LEN));
      return;
    }
}

/* ---- rx entry: parse the ethernet frame ---- */

static void net_rx_frame(const uint8_t *frame, uint32_t len) {
  if (len < ETH_HDR_LEN)
    return;
  stats.rx_pkts++;
  stats.rx_bytes += len;
  uint16_t type = get_be16(&((const struct eth_hdr *)frame)->type);
  if (type == ETH_TYPE_ARP)
    arp_input(frame, len);
  else if (type == ETH_TYPE_IPV4)
    ipv4_input(frame, len);
}

/* ---- wait/pump: pred runs with irqs off under sched_lock, must not block */

enum { WAIT_ARP = 1, WAIT_PING, WAIT_UDP };
struct rx_wait_ctx {
  int kind;
  uint32_t a;
  uint8_t mac[6];
};

static bool rx_pred(void *ctx_) {
  struct rx_wait_ctx *c = (struct rx_wait_ctx *)ctx_;
  uint8_t buf[hal::virtio_net::VNET_FRAME_MAX];
  uint32_t n;
  while ((n = hal::virtio_net::vnet_rx_pop(buf, sizeof(buf))))
    net_rx_frame(buf, n);
  switch (c->kind) {
  case WAIT_ARP:
    return arp_lookup(c->a, c->mac);
  case WAIT_PING:
    return ping_got;
  case WAIT_UDP:
    return stats.udp_rx >= c->a;
  }
  return false;
}

static bool net_wait(int kind, uint32_t a, uint32_t timeout_ms,
                     uint8_t *mac_out) {
  struct rx_wait_ctx c = {.kind = kind, .a = a, .mac = {0}};
  bool ok = hal::virtio_net::vnet_rx_wait(rx_pred, &c, timeout_ms);
  tx_flush();
  if (mac_out)
    memcpy(mac_out, c.mac, 6);
  return ok;
}

static bool arp_resolve(uint32_t ip, uint8_t out[6], uint32_t timeout_ms) {
  if (arp_lookup(ip, out))
    return true;
  static const uint8_t bcast[6] = {0xff, 0xff, 0xff, 0xff, 0xff, 0xff};
  uint8_t req[ETH_HDR_LEN + sizeof(struct arp_pkt)];
  arp_build(req, ARP_OP_REQUEST, bcast, ip);
  stats.arp_tx++;
  net_send_frame(req, sizeof(req));
  return net_wait(WAIT_ARP, ip, timeout_ms, out);
}

/* ---- ipv4 send (with loopback for our own address) ---- */

static uint16_t ip_id_counter;

static int ipv4_send(uint32_t dst, uint8_t proto, const uint8_t *payload,
                     uint16_t plen) {
  if (!up || !ip_addr)
    return MOOSK_EIO;
  uint8_t frame[hal::virtio_net::VNET_FRAME_MAX];
  if ((uint32_t)ETH_HDR_LEN + IP_HDR_MIN + plen > sizeof(frame))
    return MOOSK_EIO;
  struct eth_hdr *eth = (struct eth_hdr *)frame;
  struct ip_hdr *ip = (struct ip_hdr *)(frame + ETH_HDR_LEN);

  bool loopback = dst == ip_addr;
  if (loopback) {
    memcpy(eth->dst, mac, 6);
  } else {
    uint32_t next_hop =
        (dst & 0xffffff00u) == (ip_addr & 0xffffff00u) ? dst : gw_addr;
    if (!next_hop || !arp_resolve(next_hop, eth->dst, NET_ARP_TIMEOUT_MS))
      return MOOSK_EIO;
  }
  memcpy(eth->src, mac, 6);
  put_be16(&eth->type, ETH_TYPE_IPV4);
  ip->ver_ihl = 0x45;
  ip->tos = 0;
  put_be16(&ip->tot_len, (uint16_t)(IP_HDR_MIN + plen));
  put_be16(&ip->id, ++ip_id_counter);
  put_be16(&ip->frag, 0);
  ip->ttl = IP_TTL;
  ip->proto = proto;
  ip->csum = 0;
  put_be32(&ip->src, ip_addr);
  put_be32(&ip->dst, dst);
  put_be16(&ip->csum, (uint16_t)~csum(ip, IP_HDR_MIN, 0));
  memcpy(frame + ETH_HDR_LEN + IP_HDR_MIN, payload, plen);
  uint32_t flen = ETH_HDR_LEN + IP_HDR_MIN + plen;
  if (loopback) {
    net_rx_frame(frame, flen);
    return 0;
  }
  return net_send_frame(frame, flen);
}

static void net_ping(struct console *con, uint32_t dst, unsigned count) {
  for (unsigned s = 1; s <= count; s++) {
    struct {
      struct icmp_echo icmp;
      uint8_t payload[8];
    } pkt = {};
    pkt.icmp.type = ICMP_TYPE_ECHO_REQUEST;
    put_be16(&pkt.icmp.id, ICMP_ECHO_ID);
    put_be16(&pkt.icmp.seq, (uint16_t)s);
    memset(pkt.payload, (int)(0x40 + s), sizeof(pkt.payload));
    put_be16(&pkt.icmp.csum, (uint16_t)~csum(&pkt, sizeof(pkt), 0));
    ping_got = false;
    int rc = ipv4_send(dst, IP_PROTO_ICMP, (const uint8_t *)&pkt, sizeof(pkt));
    if (rc == 0)
      stats.icmp_tx++;
    bool ok = rc == 0 && net_wait(WAIT_PING, 0, NET_PING_TIMEOUT_MS, nullptr);
    sh_printf(con, "net: ping ");
    print_ip(con, dst);
    sh_printf(con, " seq %u %s\n", s, ok ? "reply ok" : "timeout");
  }
}

/* ---- udp echo handler (net udpecho <port>) ---- */

static void udp_echo_handler(uint32_t src_ip, uint16_t src_port,
                             uint16_t dst_port, const uint8_t *payload,
                             uint16_t len) {
  uint8_t frame[hal::virtio_net::VNET_FRAME_MAX];
  if ((uint32_t)ETH_HDR_LEN + IP_HDR_MIN + UDP_HDR_LEN + len > sizeof(frame))
    return;
  uint8_t dst_mac[6];
  if (src_ip == ip_addr) {
    memcpy(dst_mac, mac, 6); /* loopback */
  } else {
    uint32_t next_hop =
        (src_ip & 0xffffff00u) == (ip_addr & 0xffffff00u) ? src_ip : gw_addr;
    if (!next_hop || !arp_lookup(next_hop, dst_mac))
      return; /* cannot answer without the peer's mac */
  }
  struct eth_hdr *eth = (struct eth_hdr *)frame;
  struct ip_hdr *ip = (struct ip_hdr *)(frame + ETH_HDR_LEN);
  struct udp_hdr *udp = (struct udp_hdr *)(frame + ETH_HDR_LEN + IP_HDR_MIN);
  memcpy(eth->dst, dst_mac, 6);
  memcpy(eth->src, mac, 6);
  put_be16(&eth->type, ETH_TYPE_IPV4);
  ip->ver_ihl = 0x45;
  ip->tos = 0;
  put_be16(&ip->tot_len, (uint16_t)(IP_HDR_MIN + UDP_HDR_LEN + len));
  put_be16(&ip->id, ++ip_id_counter);
  put_be16(&ip->frag, 0);
  ip->ttl = IP_TTL;
  ip->proto = IP_PROTO_UDP;
  ip->csum = 0;
  put_be32(&ip->src, ip_addr);
  put_be32(&ip->dst, src_ip);
  put_be16(&ip->csum, (uint16_t)~csum(ip, IP_HDR_MIN, 0));
  put_be16(&udp->src, dst_port);
  put_be16(&udp->dst, src_port);
  put_be16(&udp->len, (uint16_t)(UDP_HDR_LEN + len));
  put_be16(&udp->csum, 0);
  memcpy(frame + ETH_HDR_LEN + IP_HDR_MIN + UDP_HDR_LEN, payload, len);
  stats.udp_tx++;
  uint32_t flen = ETH_HDR_LEN + IP_HDR_MIN + UDP_HDR_LEN + len;
  if (src_ip == ip_addr)
    net_rx_frame(frame, flen); /* loopback: deliver to our own rx path */
  else
    tx_queue(frame, flen);
}

/* ---- shell ---- */

static bool parse_ipv4(moosk::strref s, uint32_t *out) {
  uint32_t ip = 0;
  for (int part = 0; part < 4; part++) {
    uint32_t v = 0;
    unsigned i = 0;
    while (i < s.size() && s.data()[i] >= '0' && s.data()[i] <= '9') {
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

static void print_mac(struct console *con, const uint8_t m[6]) {
  sh_printf(con, "%02x:%02x:%02x:%02x:%02x:%02x", m[0], m[1], m[2], m[3], m[4],
            m[5]);
}

SHELL_CMD(
    "net",
    "net status/ops: net | addr <ip> [gw] | arp <ip> | ping <ip> [n] | "
    "udpecho <port> | udp <ip> <port> <text>",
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
                  "udp %u/%u drops %u\n",
                  s->rx_pkts, s->tx_pkts, s->rx_bytes, s->tx_bytes, s->arp_rx,
                  s->arp_tx, s->icmp_rx, s->icmp_tx, s->udp_rx, s->udp_tx,
                  s->drops + hal::virtio_net::vnet_rx_drops());
        return 0;
      }
      if (argv[1] == "addr" && argc >= 3) {
        uint32_t ip;
        uint32_t gw = 0;
        if (!parse_ipv4(argv[2], &ip)) {
          sh_printf(con, "moosk: net: bad ip\n");
          return 0;
        }
        if (argc >= 4 && !parse_ipv4(argv[3], &gw)) {
          sh_printf(con, "moosk: net: bad gw\n");
          return 0;
        }
        ip_addr = ip;
        gw_addr = gw;
        sh_printf(con, "net: ip ");
        print_ip(con, ip_addr);
        sh_printf(con, " gw ");
        print_ip(con, gw_addr);
        sh_printf(con, "\n");
        return 0;
      }
      if (argv[1] == "arp" && argc >= 3) {
        uint32_t ip;
        if (!parse_ipv4(argv[2], &ip)) {
          sh_printf(con, "moosk: net: bad ip\n");
          return 0;
        }
        uint8_t m[6];
        sh_printf(con, "net: arp ");
        print_ip(con, ip);
        if (arp_resolve(ip, m, NET_ARP_TIMEOUT_MS)) {
          sh_printf(con, " is at ");
          print_mac(con, m);
          sh_printf(con, "\n");
        } else {
          sh_printf(con, " timeout\n");
        }
        return 0;
      }
      if (argv[1] == "ping" && argc >= 3) {
        uint32_t ip;
        if (!parse_ipv4(argv[2], &ip)) {
          sh_printf(con, "moosk: net: bad ip\n");
          return 0;
        }
        uint32_t count = 1;
        if (argc >= 4)
          u32_parse(argv[3], &count);
        if (!count)
          count = 1;
        net_ping(con, ip, count);
        return 0;
      }
      if (argv[1] == "udpecho" && argc >= 3) {
        uint32_t port;
        if (u32_parse(argv[2], &port) || !port || port > 0xffff) {
          sh_printf(con, "moosk: net: bad port\n");
          return 0;
        }
        for (unsigned i = 0; i < NET_UDP_HANDLERS; i++)
          if (!udp_handlers[i].fn) {
            udp_handlers[i].port = (uint16_t)port;
            udp_handlers[i].fn = udp_echo_handler;
            sh_printf(con, "net: udp echo on %u\n", port);
            return 0;
          }
        sh_printf(con, "moosk: net: handler table full\n");
        return 0;
      }
      if (argv[1] == "udp" && argc >= 5) {
        uint32_t ip;
        uint32_t port;
        if (!parse_ipv4(argv[2], &ip) || u32_parse(argv[3], &port) || !port ||
            port > 0xffff) {
          sh_printf(con, "moosk: net: bad addr/port\n");
          return 0;
        }
        uint16_t tlen = (uint16_t)argv[4].size();
        if (tlen > hal::virtio_net::VNET_FRAME_MAX)
          tlen = hal::virtio_net::VNET_FRAME_MAX;
        uint8_t pkt[UDP_HDR_LEN + hal::virtio_net::VNET_FRAME_MAX];
        struct udp_hdr *udp = (struct udp_hdr *)pkt;
        put_be16(&udp->src, NET_UDP_SRC_PORT);
        put_be16(&udp->dst, (uint16_t)port);
        put_be16(&udp->len, (uint16_t)(UDP_HDR_LEN + tlen));
        put_be16(&udp->csum, 0); /* no checksum (allowed for ipv4) */
        memcpy(pkt + UDP_HDR_LEN, argv[4].data(), tlen);
        uint32_t before = stats.udp_rx;
        int rc =
            ipv4_send(ip, IP_PROTO_UDP, pkt, (uint16_t)(UDP_HDR_LEN + tlen));
        if (rc == 0)
          stats.udp_tx++;
        tx_flush();
        sh_printf(con, "net: udp tx %u bytes to ",
                  (unsigned)(UDP_HDR_LEN + tlen));
        print_ip(con, ip);
        sh_printf(con, ":%u ", port);
        if (rc)
          sh_printf(con, "send failed\n");
        else if (net_wait(WAIT_UDP, before + 1, NET_UDP_TIMEOUT_MS, nullptr))
          sh_printf(con, "reply ok\n");
        else
          sh_printf(con, "no reply\n");
        return 0;
      }
      sh_printf(con, "moosk: net: unknown subcommand\n");
      return 0;
    });

/* ---- init / accessors ---- */

int net_init(void) {
  if (!hal::virtio_net::vnet_up())
    return -1;
  hal::virtio_net::vnet_mac(mac);
  up = true;
  return 0;
}

bool net_up(void) { return up; }
void net_mac(uint8_t out[6]) { memcpy(out, mac, 6); }
bool net_addr(uint32_t *ipv4, uint32_t *gw) {
  *ipv4 = ip_addr;
  *gw = gw_addr;
  return up;
}
const struct iface_stats *net_stats(void) { return &stats; }

} /* namespace net */
} /* namespace moos */

#endif /* MOOSK_CFG_DRIVERS_NET */
