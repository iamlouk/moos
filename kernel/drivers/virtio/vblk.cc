/* virtio-blk (device id 2) as a moos block_dev. One request virtqueue;
 * each request is a 3-descriptor chain: 16-byte header (type/reserved/sector),
 * data buffer (device-writable on reads), 1-byte status. Synchronous submit
 * + wait on the queue waitq, serialized by the per-queue xfer_lock exactly
 * like vq_xfer: BKL-free contexts on other harts can issue requests
 * concurrently, so the ring push + completion wait must be single-in-flight
 * per queue. */

#include <stdbool.h>
#include <stdint.h>

#include "../block/block.hh"
#include "config.hh"
#include "virtio.hh"

#include "../../hal.hh"
#include "../../printk.hh"
#include "../../sched.hh"
#include "../../trap.hh"

/* from <linux/virtio_blk.h> */
#define VIRTIO_DEVID_BLK 2
#define VIRTIO_BLK_T_IN 0
#define VIRTIO_BLK_T_OUT 1
#define VIRTIO_BLK_T_FLUSH 4

#define VBLK_QUEUE_SIZE cfg::virtio_blk_queue
#define VBLK_SECTOR 512u

struct virtio_blk_outhdr {
  uint32_t type;
  uint32_t reserved;
  uint64_t sector;
} __attribute__((packed));

namespace moos {
namespace hal {
namespace virtio_blk {

static struct virtio::virtio_dev dev;
static struct virtio::virtqueue q;
static struct virtio::virtio_loc loc;
static struct block_dev bdev;
static bool ready;

static bool vq_done(void *ctx) {
  struct virtio::virtqueue *vq = (struct virtio::virtqueue *)ctx;
  return vq->used->idx != vq->last_used;
}

/* one request; data may be NULL for FLUSH. Returns the device status byte. */
static int vblk_req(uint32_t type, uint64_t sector, void *data, uint32_t len) {
  /* the static hdr/status and the desc/avail ring push below are
   * single-in-flight per-queue state: held under the per-queue xfer_lock
   * across the completion wait, same discipline as vq_xfer */
  static struct virtio_blk_outhdr hdr;
  static uint8_t status;
  moosk::guard<sleep_lock> g(&q.xfer_lock);
  hdr.type = type;
  hdr.reserved = 0;
  hdr.sector = sector;
  status = 0xFF;

  q.desc[0].addr = (uintptr_t)&hdr;
  q.desc[0].len = sizeof(hdr);
  q.desc[0].flags = VQ_DESC_F_NEXT;
  q.desc[0].next = 1;
  unsigned status_idx = 1;
  if (len) { /* FLUSH has no data descriptor; QEMU rejects zero-sized ones */
    q.desc[1].addr = (uintptr_t)data;
    q.desc[1].len = len;
    q.desc[1].flags =
        (type == VIRTIO_BLK_T_IN ? VQ_DESC_F_WRITE : 0) | VQ_DESC_F_NEXT;
    q.desc[1].next = 2;
    status_idx = 2;
  }
  q.desc[status_idx].addr = (uintptr_t)&status;
  q.desc[status_idx].len = 1;
  q.desc[status_idx].flags = VQ_DESC_F_WRITE;
  q.desc[status_idx].next = 0;

  hal_fence_i();
  q.avail->ring[q.avail->idx % q.size] = 0;
  volatile uint16_t *idx = &q.avail->idx;
  *idx = *idx + 1;
  hal_fence_i();
  virtio::virtio_notify(&q);

  if (sched_may_block()) {
    hal_irq_disable();
    sched_wait_until(&q.wq, vq_done, &q);
    hal_irq_enable();
  } else {
    /* boot ctx: bounded poll, NOT a waitq — no scheduler yet and the
     * device irq is not enabled, so nothing guaranteed wakes a parked
     * hart (see vq_xfer); the device DMA-updates the used ring */
    while (q.used->idx == q.last_used)
      hal_idle();
  }
  q.last_used = q.used->idx;
  return status == 0 ? 0 : -1;
}

static int bdev_read(struct block_dev *d, uint64_t lba, void *buf,
                     uint32_t nsec) {
  (void)d;
  return vblk_req(VIRTIO_BLK_T_IN, lba, buf, nsec * VBLK_SECTOR);
}

static int bdev_write(struct block_dev *d, uint64_t lba, const void *buf,
                      uint32_t nsec) {
  (void)d;
  return vblk_req(VIRTIO_BLK_T_OUT, lba, (void *)buf, nsec * VBLK_SECTOR);
}

static int bdev_flush(struct block_dev *d) {
  (void)d;
  return vblk_req(VIRTIO_BLK_T_FLUSH, 0, nullptr, 0);
}

int vblk_init(void) {
  if (ready)
    return 0;
  if (virtio::virtio_find(VIRTIO_DEVID_BLK, &loc))
    return -1;
  if (virtio::virtio_dev_init(&dev, &loc, VIRTIO_F_VERSION_1))
    return -1;
  if (virtio::virtio_queue_init(&dev, 0, &q, VBLK_QUEUE_SIZE))
    return -1;

  /* capacity (in 512-byte sectors) lives at config offset 0 */
  uint64_t capacity = 0;
  virtio::virtio_config_read(&dev, 0, &capacity, sizeof(capacity));

  bdev.name = "vblk0";
  bdev.sector_size = VBLK_SECTOR;
  bdev.num_sectors = capacity;
  bdev.read_sectors = bdev_read;
  bdev.write_sectors = bdev_write;
  bdev.flush = bdev_flush;
  bdev.priv = nullptr;
  if (block_register(&bdev))
    return -1;

  ready = true;
  /* shared virtio isr acks the device and wakes the queue waitq */
  if (virtio::virtio_irq_init(&dev, loc.irq))
    return -1;
  irq_enable(loc.irq);
  return 0;
}

} /* namespace virtio_blk */
} /* namespace hal */
} /* namespace moos */
