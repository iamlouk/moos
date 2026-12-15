/* Minimal net stack on top of virtio-net (kernel/drivers/virtio/vnet.cc):
 * Ethernet II + ARP + IPv4 + ICMP echo + UDP. No net task: the driver isr
 * queues raw frames, the stack processes them inside the waiters' preds
 * (vnet_rx_wait) or explicit pumps. */
#ifndef NET_HH
#define NET_HH

#include <stdbool.h>
#include <stdint.h>

namespace moos {
namespace net {

struct iface_stats {
  uint32_t rx_pkts, tx_pkts, rx_bytes, tx_bytes;
  uint32_t arp_rx, arp_tx, ip_rx, icmp_rx, icmp_tx, udp_rx, udp_tx;
  uint32_t drops; /* rx frames dropped (ring full) */
};

int net_init(void); /* 0 = virtio-net device present, stack enabled */
bool net_up(void);
void net_mac(uint8_t out[6]);
bool net_addr(uint32_t *ipv4,
              uint32_t *gw); /* host byte order, false = unset */
const struct iface_stats *net_stats(void);

} /* namespace net */
} /* namespace moos */

#endif /* NET_HH */
