/* Virtio core: transport discovery + split-virtqueue xfer + device irq.
 * Transport specifics live in virtio_mmio.c / virtio_pci.c. */
#include <stdint.h>

#include "config.hh"
#include "drivers/virtio/virtio.hh"
#include "dtb.hh"
#include "hal.hh"
#include "mm.hh"
#include "moosk/moosk.hh"
#include "moosk/string.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "trap.hh"
#include "util.hh"
namespace moos {
namespace hal {
namespace virtio {

static struct waitq vq_wq; /* tasks waiting for queue completion */

/* pred for the completion wait */
static bool vq_completed(void *ctx) {
  struct virtqueue *q = (struct virtqueue *)ctx;
  return q->used->idx != q->last_used;
}

int virtio_find(uint32_t devid, struct virtio_loc *loc) {
#if MOOSK_CFG_DRIVERS_VIRTIO_MMIO
  if (!virtio_mmio_find(devid, loc))
    return 0;
#endif
#if MOOSK_CFG_DRIVERS_VIRTIO_PCI
  return virtio_pci_find(devid, loc);
#else
  return 1;
#endif
}

int virtio_dev_init(struct virtio_dev *d, const struct virtio_loc *loc,
                    uint64_t feats) {
  memset(d, 0, sizeof(*d));
  d->trans = loc->trans;
  d->base = loc->base;
  d->priv = loc->priv;
  return d->trans->dev_init(d, feats);
}

int virtio_queue_init(struct virtio_dev *d, unsigned idx, struct virtqueue *q,
                      uint16_t qsize) {
  return d->trans->queue_init(d, idx, q, qsize);
}

void virtio_notify(const struct virtqueue *q) { q->dev->trans->notify(q); }

void virtio_config_read(const struct virtio_dev *d, unsigned off, void *buf,
                        unsigned len) {
  d->trans->config_read(d, off, buf, len);
}

int vq_xfer(struct virtqueue *q, void *req, uint32_t req_len, void *resp,
            uint32_t resp_cap, uint32_t *resp_len) {
  q->desc[0].addr = (uintptr_t)req;
  q->desc[0].len = req_len;
  q->desc[0].flags = VQ_DESC_F_NEXT;
  q->desc[0].next = 1;
  q->desc[1].addr = (uintptr_t)resp;
  q->desc[1].len = resp_cap;
  q->desc[1].flags = VQ_DESC_F_WRITE;
  q->desc[1].next = 0;

  hal_fence_i();
  q->avail->ring[q->avail->idx % q->size] = 0;
  {
    volatile uint16_t *idx = &q->avail->idx;
    *idx = *idx + 1;
  }
  hal_fence_i();
  virtio_notify(q);
  pr_dbg("virtio: notify req=%u\n", req_len);

  /* completion: sleep on the virtio irq (any task context, incl. task
   * trap handlers, may sleep); boot ctx idles (no scheduler yet) */
  if (sched_started()) {
    hal_irq_disable();
    sched_wait_until(&vq_wq, vq_completed, q);
    hal_irq_enable();
  } else {
    while (q->used->idx == q->last_used)
      hal_idle();
  }
  q->last_used = q->used->idx;
  volatile struct virtq_used_elem *e =
      &q->used->ring[(q->last_used - 1) % q->size];
  if (resp_len)
    *resp_len = e->len;
  return 0;
}

/* ---- device irq ---- */
static struct virtio_dev *irq_dev;

static void virtio_isr(void) {
  if (irq_dev && irq_dev->trans->int_ack(irq_dev, 1))
    sched_wake_all(&vq_wq);
}

int virtio_irq_init(struct virtio_dev *dev, uint32_t irq) {
  irq_dev = dev;
  trap_irq_register(irq, virtio_isr);
  irq_enable(irq);
  return 0;
}

/* ---- shell ---- */
static int cmd_virtio(struct console *con, int argc, const char *const *argv) {
  (void)argc;
  (void)argv;
#if MOOSK_CFG_DRIVERS_VIRTIO_MMIO
  virtio_mmio_dump(con);
#endif
#if MOOSK_CFG_DRIVERS_VIRTIO_PCI
  virtio_pci_dump(con);
#endif
  return 0;
}
SHELL_CMD("virtio", "list virtio devices", cmd_virtio);
} /* namespace virtio */
} /* namespace hal */
} /* namespace moos */
