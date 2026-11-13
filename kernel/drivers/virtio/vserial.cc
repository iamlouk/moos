/* virtio-serial (virtconsole, port 0, no MULTIPORT): a console channel
 * over a virtqueue pair — rx q0 (posted writable buffer, refilled in the
 * isr), tx q1 (single descriptor, sleeps in task context). */
#include <stdbool.h>
#include <stdint.h>

#include "console.hh"
#include "drivers/rxring.hh"
#include "drivers/virtio/virtio.hh"
#include "hal.hh"
#include "printk.hh"
#include "sched.hh"
#include "trap.hh"
#include "util.hh"
#include "vserial.hh"
namespace moos {
namespace hal {
namespace virtio_serial {

#define VS_BUFSZ 512
#define RXRING 1024

static struct virtio::virtio_dev dev;
static struct virtio::virtqueue rxq, txq;
static struct virtio::virtio_loc loc;
static struct console *con;
static struct waitq tx_wq; /* tx completion waiters */

static uint8_t portbuf[VS_BUFSZ] __attribute__((aligned(8)));
static volatile char rxbuf[RXRING];
static struct rxring rx;
static uint16_t tx_last_used; /* completions consumed by the isr */
static uint16_t tx_posted;    /* buffers posted by the tx path */

/* pred for the tx completion wait */
static bool tx_acked(void *ctx) {
  (void)ctx;
  return tx_last_used == tx_posted;
}
static bool ready;

/* device irq: ack, collect tx completions, refill rx into the ring.
 * ACK FIRST, ALWAYS: the line is level-triggered and only deasserts on
 * the ack — returning early (!ready, e.g. an irq racing the init tail)
 * leaves it asserted and the PLIC re-raises forever: an interrupt storm
 * that livelocks the cpu (no ticks, no tasks — the -smp wedges). */
static void vserial_isr(void) {
  /* ack BOTH queues: rx q0 + tx q1 (pci: reports the pending bit) */
  if (!dev.trans->int_ack(&dev, 3))
    return;
  if (!ready)
    return;

  if (txq.used->idx != tx_last_used) {
    tx_last_used = txq.used->idx;
    sched_wake_all(&tx_wq);
  }

  while (rxq.used->idx != rxq.last_used) {
    volatile struct virtio::virtq_used_elem *e =
        &rxq.used->ring[rxq.last_used % rxq.size];
    uint32_t n = e->len;
    if (n > VS_BUFSZ)
      n = VS_BUFSZ;
    for (uint32_t i = 0; i < n; i++)
      rx.push((char)portbuf[i]);
    rxq.last_used++;
    /* repost the buffer for the next host write */
    rxq.avail->ring[rxq.avail->idx % rxq.size] = 0;
    {
      volatile uint16_t *idx = &rxq.avail->idx;
      *idx = *idx + 1;
    }
    virtio::virtio_notify(&rxq);
  }
  sched_wake_all(&con->rx_wq);
}

/* one tx transfer: buf must stay stable until completion (caller stack) */
static int vserial_tx(const char *buf, uint32_t len) {
  if (!ready || !len)
    return 0;
  if (len > VS_BUFSZ)
    len = VS_BUFSZ;

  txq.desc[0].addr = (uintptr_t)buf;
  txq.desc[0].len = len;
  txq.desc[0].flags = 0; /* device-readable */
  txq.desc[0].next = 0;

  hal_fence_io();
  txq.avail->ring[txq.avail->idx % txq.size] = 0;
  {
    volatile uint16_t *idx = &txq.avail->idx;
    *idx = *idx + 1;
  }
  hal_fence_io();
  virtio::virtio_notify(&txq);
  tx_posted++;

  /* wait for OUR buffer: the isr consumes completions into
   * tx_last_used, so compare against what we posted — watching
   * txq.used->idx == tx_last_used here loses the wakeup when the isr
   * consumes the completion before this task queues itself */
  if (sched_may_block()) {
    hal_irq_disable();
    sched_wait_until(&tx_wq, tx_acked, nullptr);
    hal_irq_enable();
  } else {
    /* boot ctx: bounded spin, NOT wfi — no scheduler and no guaranteed
     * wakeup source (see vq_xfer); the isr updates tx_last_used by irq */
    while (tx_last_used != tx_posted)
      ;
  }
  return (int)len;
}

/* ---- uart_ops vtable for the console channel ---- */

static void vs_init(uintptr_t base, uint32_t clock_hz) {
  (void)base;
  (void)clock_hz; /* device init done in vserial_init() */
}

static void vs_putc(uintptr_t base, char c) {
  (void)base;
  vserial_tx(&c, 1);
}

static void vs_puts(uintptr_t base, moosk::strref s) {
  (void)base;
  unsigned n = s.size();
  const char *p = s.data();
  while (n) {
    uint32_t chunk = n > VS_BUFSZ ? VS_BUFSZ : (uint32_t)n;
    vserial_tx(p, chunk);
    p += chunk;
    n -= chunk;
  }
}

static void vs_irq_enable(uintptr_t base) {
  (void)base; /* irq wired in vserial_init() */
}

static void vs_rx_isr(void) {
  (void)0; /* drained by vserial_isr (the registered irq handler) */
}

static int vs_getc_nb(void) { return rx.pop(); }

static bool vs_rx_pending(void) { return rx.pending(); }

static void vs_rx_push(char c) { rx.push(c); }

static unsigned vs_rx_drops(void) { return rx.drops; }

const struct uart_ops vserial_uart_ops = {
    .name = "virtio-console",
    .init = vs_init,
    .putc = vs_putc,
    .puts = vs_puts,
    .irq_enable = vs_irq_enable,
    .rx_isr = vs_rx_isr,
    .getc_nb = vs_getc_nb,
    .rx_pending = vs_rx_pending,
    .rx_push = vs_rx_push,
    .rx_drops = vs_rx_drops,
};

/* probe + bring up the port; returns the console channel, NULL if the
 * dtb has no virtio-serial device */
struct console *vserial_init(void) {
  if (ready)
    return con;
  if (virtio::virtio_find(VIRTIO_DEVID_CONSOLE, &loc))
    return NULL;
  if (virtio::virtio_dev_init(&dev, &loc, VIRTIO_F_VERSION_1))
    return NULL;
  if (virtio::virtio_queue_init(&dev, 0, &rxq, 8) ||
      virtio::virtio_queue_init(&dev, 1, &txq, 8))
    return NULL;

  con = console_register(&vserial_uart_ops, 0);
  if (!con)
    return NULL;

  rx.init(rxbuf, RXRING);
  trap_irq_register(loc.irq, vserial_isr);
  irq_enable(loc.irq);

  /* post one rx buffer for host input */
  rxq.desc[0].addr = (uintptr_t)portbuf;
  rxq.desc[0].len = VS_BUFSZ;
  rxq.desc[0].flags = VQ_DESC_F_WRITE;
  rxq.desc[0].next = 0;
  rxq.avail->ring[0] = 0;
  rxq.avail->idx = 1;
  hal_fence_i();
  virtio::virtio_notify(&rxq);

  tx_last_used = 0;
  ready = true;
  return con;
}
} /* namespace virtio_serial */
} /* namespace hal */
} /* namespace moos */
