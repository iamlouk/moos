/* virtio-mmio transport + split virtqueue (modern v2, polling). */
#ifndef VIRTIO_H
#define VIRTIO_H

#include <stdint.h>

#define VIRTIO_DEVID_CONSOLE 3
#define VIRTIO_DEVID_9P 9

/* register offsets (see qemu include/standard-headers/linux/virtio_mmio.h) */
enum {
  VMM_MAGIC = 0x000,
  VMM_VERSION = 0x004,
  VMM_DEVID = 0x008,
  VMM_VENDORID = 0x00c,
  VMM_DEVFEAT = 0x010,    /* R, selected by DEVFEATSEL */
  VMM_DEVFEATSEL = 0x014, /* W */
  VMM_DRVFEAT = 0x020,    /* W, selected by DRVFEATSEL */
  VMM_DRVFEATSEL = 0x024, /* W */
  VMM_QSEL = 0x030,       /* W */
  VMM_QNUMMAX = 0x034,    /* R */
  VMM_QNUM = 0x038,       /* W */
  VMM_QREADY = 0x044,     /* RW */
  VMM_QNOTIFY = 0x050,    /* W */
  VMM_INTSTATUS = 0x060,  /* R */
  VMM_INTACK = 0x064,     /* W */
  VMM_STATUS = 0x070,     /* RW */
  VMM_QDESC = 0x080,      /* W, 64-bit in two halves */
  VMM_QAVAIL = 0x090,
  VMM_QUSED = 0x0a0,
  VMM_CONFIG = 0x100,
};

/* split virtqueue descriptor flags */
#define VQ_DESC_F_NEXT 0x1u
#define VQ_DESC_F_WRITE 0x2u

#define VIRTIO_S_ACKNOWLEDGE 0x01u
#define VIRTIO_S_DRIVER 0x02u
#define VIRTIO_S_DRIVER_OK 0x04u
#define VIRTIO_S_FEATURES_OK 0x08u
#define VIRTIO_S_FAILED 0x80u

#define VIRTIO_F_VERSION_1 (1ULL << 32)
#define VIRTIO_9P_F_MOUNT_TAG (1ULL << 0)

struct virtio_dev {
  uintptr_t base;
  uint32_t devid;
};

struct virtq_desc {
  uint64_t addr;
  uint32_t len;
  uint16_t flags;
  uint16_t next;
};

struct virtq_avail {
  uint16_t flags, idx;
  uint16_t ring[]; /* size entries + used_event */
};

struct virtq_used_elem {
  uint32_t id, len;
};

struct virtq_used {
  uint16_t flags, idx;
  struct virtq_used_elem ring[]; /* size entries + avail_event */
};

struct virtqueue {
  struct virtio_dev *dev;
  volatile struct virtq_desc *desc;
  volatile struct virtq_avail *avail;
  volatile struct virtq_used *used;
  uint16_t size;
  uint16_t last_used;
};

/* first virtio-mmio device with this id; base + PLIC irq from dtb */
struct virtio_loc {
  uintptr_t base;
  uint32_t irq;
};

int virtio_find(uint32_t devid, struct virtio_loc *loc);
int virtio_dev_init(struct virtio_dev *d, uintptr_t base, uint64_t feats);
int virtio_irq_init(struct virtio_dev *dev, uint32_t irq);
int virtio_queue_init(struct virtio_dev *d, unsigned idx, struct virtqueue *q,
                      uint16_t qsize);
/* synchronous two-descriptor chain: req -> resp, poll for completion */
int vq_xfer(struct virtqueue *q, void *req, uint32_t req_len, void *resp,
            uint32_t resp_cap, uint32_t *resp_len);

#endif /* VIRTIO_H */
