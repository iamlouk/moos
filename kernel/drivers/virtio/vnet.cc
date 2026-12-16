/* virtio-net (device id 1): one rx virtqueue (permanently posted writable
 * buffers, refilled by the isr) + one tx virtqueue (a small pool of frame
 * buffers recycled on completion). Modern (VERSION_1) only: every packet is
 * prefixed with the 12-byte virtio_net_hdr_v1. No polling — completions wake
 * the queue waitqs from the device irq. The net stack (kernel/net.cc) polls
 * queued frames via vnet_rx_pop inside its own wait preds. */
#include <stdbool.h>
#include <stdint.h>

#include "config.hh"
#include "drivers/virtio/virtio.hh"
#include "hal.hh"
#include "moosk/moosk.hh" /* moosk::spinlock, freestanding memcpy/memset */
#include "mm.hh"
#include "printk.hh"
#include "sched.hh"
#include "trap.hh"
#include "vnet.hh"

namespace moos {
namespace hal {
namespace virtio_net {

#define VIRTIO_DEVID_NET 1
/* negotiate: modern virtio + config MAC + link status (config offset 6) */
#define VIRTIO_NET_F_MAC (1ULL << 5)
#define VIRTIO_NET_F_STATUS (1ULL << 16)
#define VIRTIO_NET_FEATS                                                       \
  (VIRTIO_F_VERSION_1 | VIRTIO_NET_F_MAC | VIRTIO_NET_F_STATUS)
#define VIRTIO_NET_S_LINK_UP 0x1u
/* net config space: mac[6] @0, status u16 @6 */
#define VNET_CFG_MAC 0
#define VNET_CFG_STATUS 6
/* isr ack mask: rxq completion bit 0 | txq completion bit 1 */
#define VNET_IRQ_ACK_MASK 3u

#define VNET_RX_BUFS cfg::net_rx_bufs /* rx descriptors permanently posted */
#define VNET_TX_BUFS cfg::net_tx_bufs /* tx frame buffers, 2 descriptors each */

struct virtio_net_hdr_v1 {
  uint8_t flags;
  uint8_t gso_type;
  uint16_t hdr_len;
  uint16_t gso_size;
  uint16_t csum_start;
  uint16_t csum_offset;
  uint16_t num_buffers;
} __attribute__((packed));

static struct virtio::virtio_dev dev;
static struct virtio::virtqueue rxq, txq;
static struct virtio::virtio_loc loc;
static bool ready;
static bool link_up;
static uint8_t mac[VNET_MAC_LEN];

/* rx: the isr copies each completed frame into one ring slot and reposts
 * the descriptor buffer immediately (double duty: slot + desc buffer) */
static uint8_t rx_frames[VNET_RX_BUFS][VNET_BUF_SIZE];
static uint16_t rx_len[VNET_RX_BUFS];
static volatile unsigned rx_head, rx_tail; /* ring of frame slots */
static volatile unsigned rx_drops;
static moosk::spinlock rx_lock;
static struct waitq rx_wq; /* frames available */

static uint8_t rx_bufs[VNET_RX_BUFS][VNET_BUF_SIZE] __attribute__((aligned(8)));

/* tx: frame pool; slot i owns descriptors 2i (hdr) + 2i+1 (frame) */
static uint8_t tx_bufs[VNET_TX_BUFS][VNET_BUF_SIZE] __attribute__((aligned(8)));
static struct virtio_net_hdr_v1 tx_hdrs[VNET_TX_BUFS];
static uint8_t tx_freestk[VNET_TX_BUFS];
static moosk::spinlock tx_lock;
static unsigned tx_nfree MOOSK_GUARDED_BY(tx_lock);
static struct waitq tx_wq; /* a tx buffer freed up */

static bool tx_has_free(void *ctx) {
  (void)ctx;
  moosk::guard<moosk::spinlock> g(&tx_lock);
  return tx_nfree > 0;
}

/* post tx slot id: hdr desc -> frame desc chain (both device-readable) */
static void tx_post(unsigned id, uint32_t len) MOOSK_REQUIRES(&tx_lock) {
  unsigned d = 2 * id;
  txq.desc[d].addr = (uintptr_t)&tx_hdrs[id];
  txq.desc[d].len = sizeof(tx_hdrs[id]);
  txq.desc[d].flags = VQ_DESC_F_NEXT;
  txq.desc[d].next = (uint16_t)(d + 1);
  txq.desc[d + 1].addr = (uintptr_t)(tx_bufs[id] + VNET_HDR_LEN);
  txq.desc[d + 1].len = len;
  txq.desc[d + 1].flags = 0; /* device-readable */
  txq.desc[d + 1].next = 0;
  hal_fence_io();
  txq.avail->ring[txq.avail->idx % txq.size] = (uint16_t)d;
  volatile uint16_t *idx = &txq.avail->idx;
  *idx = *idx + 1;
  hal_fence_io();
  virtio::virtio_notify(&txq);
}

static void rx_post(unsigned id) {
  rxq.desc[id].addr = (uintptr_t)rx_bufs[id];
  rxq.desc[id].len = VNET_BUF_SIZE;
  rxq.desc[id].flags = VQ_DESC_F_WRITE;
  rxq.desc[id].next = 0;
  hal_fence_io();
  rxq.avail->ring[rxq.avail->idx % rxq.size] = (uint16_t)id;
  volatile uint16_t *idx = &rxq.avail->idx;
  *idx = *idx + 1;
  hal_fence_io();
  virtio::virtio_notify(&rxq);
}

/* device irq: ack FIRST (level-triggered line, see vserial), then drain rx
 * completions into the frame ring (reposting each buffer) and free tx
 * buffers. Never call sched_wake_all while holding a spinlock (lock order:
 * sched_lock -> spinlock only). */
static void vnet_isr(void) {
  if (!dev.trans->int_ack(&dev, VNET_IRQ_ACK_MASK))
    return;
  if (!ready)
    return;

  while (rxq.used->idx != rxq.last_used) {
    volatile struct virtio::virtq_used_elem *e =
        &rxq.used->ring[rxq.last_used % rxq.size];
    uint32_t id = e->id, n = e->len;
    rxq.last_used++;
    if (id < VNET_RX_BUFS && n >= VNET_HDR_LEN &&
        n - VNET_HDR_LEN <= VNET_FRAME_MAX) {
      moosk::guard<moosk::spinlock> g(&rx_lock);
      unsigned next = (rx_head + 1) % VNET_RX_BUFS;
      if (next == rx_tail) {
        rx_drops = rx_drops + 1;
      } else {
        memcpy(rx_frames[rx_head], rx_bufs[id] + VNET_HDR_LEN,
               n - VNET_HDR_LEN);
        rx_len[rx_head] = (uint16_t)(n - VNET_HDR_LEN);
        rx_head = next;
      }
    }
    rx_post(id); /* the buffer goes back on the rx ring either way */
  }

  bool freed = false;
  while (txq.used->idx != txq.last_used) {
    volatile struct virtio::virtq_used_elem *e =
        &txq.used->ring[txq.last_used % txq.size];
    uint32_t id = e->id;
    txq.last_used++;
    if (id / 2 < VNET_TX_BUFS) {
      moosk::guard<moosk::spinlock> g(&tx_lock);
      tx_freestk[tx_nfree++] = (uint8_t)(id / 2);
      freed = true;
    }
  }
  if (freed)
    sched_wake_all(&tx_wq);
  sched_wake_all(&rx_wq);
}

int vnet_try_send(const uint8_t *frame, uint32_t len) {
  if (!ready || !len || len > VNET_FRAME_MAX)
    return MOOSK_EIO;
  /* save/restore like vnet_rx_pop: also called from wait preds (sched_lock
   * held, irqs already off) */
  unsigned long flags = hal_irq_save();
  int rc = MOOSK_EAGAIN;
  {
    moosk::guard<moosk::spinlock> g(&tx_lock);
    if (tx_nfree) {
      unsigned id = tx_freestk[--tx_nfree];
      memcpy(tx_bufs[id] + VNET_HDR_LEN, frame, len);
      tx_post(id, len);
      rc = 0;
    }
  }
  hal_irq_restore(flags);
  return rc;
}

int vnet_send(const uint8_t *frame, uint32_t len) {
  for (;;) {
    if (vnet_try_send(frame, len) == 0)
      return 0;
    if (sched_may_block()) {
      hal_irq_disable();
      sched_wait_until(&tx_wq, tx_has_free, nullptr);
      hal_irq_enable();
    } else {
      while (!tx_has_free(nullptr))
        hal_idle(); /* boot ctx: bounded poll */
    }
  }
}

uint32_t vnet_rx_pop(uint8_t *out, uint32_t cap) {
  uint32_t n = 0;
  /* save/restore, not disable/enable: this also runs inside a wait pred
   * (sched_lock held, irqs already off) where re-enabling would trip the
   * sched_lock irqs-off invariant */
  unsigned long flags = hal_irq_save();
  {
    moosk::guard<moosk::spinlock> g(&rx_lock);
    if (rx_head != rx_tail) {
      unsigned slot = rx_tail;
      n = rx_len[slot];
      if (n > cap)
        n = cap;
      memcpy(out, rx_frames[slot], n);
      rx_tail = (rx_tail + 1) % VNET_RX_BUFS;
    }
  }
  hal_irq_restore(flags);
  return n;
}

bool vnet_rx_wait(bool (*pred)(void *ctx), void *ctx, uint32_t timeout_ms) {
  if (!ready)
    return false;
  if (sched_may_block())
    return sched_wait_until_timeout(&rx_wq, pred, ctx, timeout_ms);
  while (!pred(ctx)) /* boot ctx: bounded poll, like vq_xfer */
    hal_idle();
  return true;
}

void vnet_rx_kick(void) { sched_wake_all(&rx_wq); }

unsigned vnet_rx_drops(void) { return rx_drops; }

bool vnet_up(void) { return ready; }
bool vnet_link_up(void) { return ready && link_up; }
void vnet_mac(uint8_t out[VNET_MAC_LEN]) { memcpy(out, mac, VNET_MAC_LEN); }

/* boot probe: single-threaded pre-scheduler context, irq enabled only after
 * ready is set (an isr hitting ready==false would ack and drop the first
 * completions on a level line) */
int vnet_init(void) MOOSK_NO_TSA {
  if (ready)
    return 0;
  if (virtio::virtio_find(VIRTIO_DEVID_NET, &loc))
    return -1;
  if (virtio::virtio_dev_init(&dev, &loc, VIRTIO_NET_FEATS))
    return -1;
  if (virtio::virtio_queue_init(&dev, 0, &rxq, VNET_RX_BUFS) ||
      virtio::virtio_queue_init(&dev, 1, &txq, 2 * VNET_TX_BUFS))
    return -1;

  virtio::virtio_config_read(&dev, VNET_CFG_MAC, mac, sizeof(mac));
  uint16_t status = 0;
  virtio::virtio_config_read(&dev, VNET_CFG_STATUS, &status, sizeof(status));
  link_up = (status & VIRTIO_NET_S_LINK_UP) != 0;

  for (unsigned i = 0; i < VNET_TX_BUFS; i++) {
    memset(&tx_hdrs[i], 0, sizeof(tx_hdrs[i]));
    tx_hdrs[i].num_buffers = 1;
    tx_freestk[tx_nfree++] = (uint8_t)i;
  }
  for (unsigned i = 0; i < VNET_RX_BUFS; i++)
    rx_post(i);

  ready = true;
  trap_irq_register(loc.irq, vnet_isr);
  irq_enable(loc.irq);
  return 0;
}

} /* namespace virtio_net */
} /* namespace hal */
} /* namespace moos */
