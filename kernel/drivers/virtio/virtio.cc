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

/* SMP: completion waits are per-QUEUE (a single shared waitq would wake
 * every device's waiters) and the device irq is registered per-DEV (one
 * static irq_dev made the last registration win, misrouting acks).
 * Queues carry an embedded waitq (zero-init = empty); the dev keeps the
 * list of its queues so its isr can wake them. */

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
  int rc = d->trans->queue_init(d, idx, q, qsize);
  if (rc)
    return rc;
  q->xfer_lock.name = "virtio-xfer"; /* statics are zero-init, ctor not run */
  q->next_vq = d->vq_list; /* the dev isr wakes every queue's waiters */
  d->vq_list = q;
  return 0;
}

/* Allocate + zero the three rings of a split virtqueue. Ring layouts:
 * avail = flags,idx,ring[size],used_event; used = flags,idx,ring[size],
 * avail_event (sizeof of the structs covers flags+idx, the trailing
 * event field is the +2). */
int vq_alloc_rings(struct virtqueue *q, uint16_t size) {
  q->desc = (volatile struct virtq_desc *)mm_alloc(size * sizeof(*q->desc),
                                                    4096);
  q->avail = (volatile struct virtq_avail *)mm_alloc(
      sizeof(*q->avail) + 2 * size + 2, 4096);
  q->used = (volatile struct virtq_used *)mm_alloc(
      sizeof(*q->used) + 8 * size + 2, 4096);
  if (!q->desc || !q->avail || !q->used)
    return MOOSK_EIO;
  memset((void *)q->desc, 0, size * sizeof(*q->desc));
  memset((void *)q->avail, 0, sizeof(*q->avail) + 2 * size + 2);
  memset((void *)q->used, 0, sizeof(*q->used) + 8 * size + 2);
  return 0;
}

void virtio_notify(const struct virtqueue *q) { q->dev->trans->notify(q); }

void virtio_config_read(const struct virtio_dev *d, unsigned off, void *buf,
                        unsigned len) {
  d->trans->config_read(d, off, buf, len);
}

/* body of vq_xfer with the per-queue xfer_lock held: TSA sees the ring
 * push + completion wait through this annotated boundary (the lock is a
 * member, so the capability expression is the pointer &q->xfer_lock) */
static int vq_xfer_locked(struct virtqueue *q, void *req, uint32_t req_len,
                          void *resp, uint32_t resp_cap, uint32_t *resp_len)
    MOOSK_REQUIRES(&q->xfer_lock) MOOSK_MAY_BLOCK {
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
   * trap handlers, may sleep); boot ctx has no scheduler yet and must
   * NOT wfi: the device's PLIC irq is not enabled during boot and STIE
   * stays off until sched_run, so no interrupt is guaranteed to wake a
   * parked hart — the device updates the used ring by DMA regardless, so
   * a plain bounded spin (like the uart boot putc) is the only correct
   * wait here (the vshell boot hang: wfi parked forever after the 3rd
   * vgpu cmd) */
  if (sched_may_block()) {
    hal_irq_disable();
    sched_wait_until(&q->wq, vq_completed, q);
    hal_irq_enable();
  } else {
    while (q->used->idx == q->last_used)
      ;
  }
  q->last_used = q->used->idx;
  volatile struct virtq_used_elem *e =
      &q->used->ring[(q->last_used - 1) % q->size];
  if (resp_len)
    *resp_len = e->len;
  return 0;
}

int vq_xfer(struct virtqueue *q, void *req, uint32_t req_len, void *resp,
            uint32_t resp_cap, uint32_t *resp_len) {
  if (q->size < 2) /* the two-descriptor chain needs desc 0 and 1 */
    return MOOSK_EIO;
  /* one in-flight request per queue, even with BKL-free guest host-calls
   * running concurrently on other harts (sleep_lock also covers the
   * completion wait below; boot ctx is single-threaded) */
  q->xfer_lock.lock("vq_xfer");
  int rc = vq_xfer_locked(q, req, req_len, resp, resp_cap, resp_len);
  q->xfer_lock.unlock("vq_xfer");
  return rc;
}

/* ---- device irq ---- */
/* per-dev registration: ack the DEV, then wake each of its queues'
 * waitq (the per-queue preds filter spurious wakes) */
#define VIRTIO_IRQ_DEVS 4
static struct virtio_dev *irq_devs[VIRTIO_IRQ_DEVS];

static void virtio_isr(struct virtio_dev *dev) {
  if (dev->trans->int_ack(dev, 1))
    for (struct virtqueue *q = dev->vq_list; q; q = q->next_vq)
      sched_wake_all(&q->wq);
}

static void virtio_irq_dispatch(void) {
  for (unsigned i = 0; i < VIRTIO_IRQ_DEVS; i++)
    if (irq_devs[i])
      virtio_isr(irq_devs[i]);
}

int virtio_irq_init(struct virtio_dev *dev, uint32_t irq) {
  for (unsigned i = 0; i < VIRTIO_IRQ_DEVS; i++) {
    if (irq_devs[i] && irq_devs[i] != dev)
      continue;
    irq_devs[i] = dev;
    trap_irq_register(irq, virtio_irq_dispatch);
    irq_enable(irq);
    return 0;
  }
  return -1;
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
