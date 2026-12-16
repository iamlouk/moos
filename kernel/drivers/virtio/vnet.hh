/* virtio-net (device id 1) driver: rxq/txq split virtqueues, interrupt
 * driven. The minimal net stack (kernel/net.cc) sits on top of this. */
#ifndef VNET_HH
#define VNET_HH

#include <stdbool.h>
#include <stdint.h>

namespace moos {
namespace hal {
namespace virtio_net {

/* max ethernet frame (excl. FCS) + the 12-byte virtio_net_hdr v1 prefix */
inline constexpr unsigned VNET_HDR_LEN = 12;
inline constexpr unsigned VNET_FRAME_MAX = 1514;
inline constexpr unsigned VNET_BUF_SIZE = VNET_HDR_LEN + VNET_FRAME_MAX;
inline constexpr unsigned VNET_MAC_LEN = 6;

int vnet_init(void); /* probe + bring up; 0 = device up */
bool vnet_up(void);
void vnet_mac(uint8_t mac[VNET_MAC_LEN]); /* valid when vnet_up() */
bool vnet_link_up(void);

/* transmit one raw ethernet frame (task ctx, may block until a tx buffer
 * frees up) */
int vnet_send(const uint8_t *frame, uint32_t len);
/* non-blocking transmit: 0 on success, MOOSK_EAGAIN when no tx buffer is
 * free right now (for irq/lock contexts that must not block and retry) */
int vnet_try_send(const uint8_t *frame, uint32_t len);

/* rx side: the isr copies completed frames into a bounded ring. Pop one
 * frame (non-blocking, any ctx); returns its length, 0 when empty. */
uint32_t vnet_rx_pop(uint8_t *out, uint32_t cap);
unsigned vnet_rx_drops(void); /* frames dropped (rx ring full) */
/* Wait until pred(ctx) holds or timeout_ms elapse. pred runs with irqs
 * off (under sched_lock) and must be non-blocking — it typically pops and
 * processes frames via vnet_rx_pop. Returns true when pred held. */
bool vnet_rx_wait(bool (*pred)(void *ctx), void *ctx, uint32_t timeout_ms);
/* Wake every vnet_rx_wait waiter. The isr does this on device rx; callers
 * in task context do it after queueing LOOPBACK frames (injected via the
 * device's inject queue or an lb ring — no isr fires for those), so
 * blocked waiters re-run their pred. Task/irq context, never under
 * sched_lock (the wake takes it). */
void vnet_rx_kick(void);

} /* namespace virtio_net */
} /* namespace hal */
} /* namespace moos */

#endif /* VNET_HH */
