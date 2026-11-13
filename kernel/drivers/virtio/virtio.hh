/* Split virtqueue core + transport abstraction (mmio / pci). */
#ifndef VIRTIO_H
#define VIRTIO_H

#include <stdint.h>

#include "../../sched.hh" /* moos::waitq, embedded by value in virtqueue */

namespace moos {

struct console;
namespace hal {
namespace virtio {

#define VIRTIO_DEVID_CONSOLE 3
#define VIRTIO_DEVID_9P 9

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
  const struct virtio_trans *trans;
  uint32_t devid;
  uintptr_t base;            /* mmio reg base OR pci bdf */
  void *priv;                /* transport-private state */
  struct virtqueue *vq_list; /* queues on this dev (isr wakes them) */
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
  struct waitq wq;      /* per-queue completion waiters (vq_xfer) */
  sleep_lock xfer_lock; /* serializes vq_xfer per queue: guests run BKL-free
                         * now, so ring push + single-in-flight can no longer
                         * rely on the big kernel lock */
  volatile struct virtq_desc *desc;
  volatile struct virtq_avail *avail;
  volatile struct virtq_used *used;
  uint16_t size;
  uint16_t last_used;
  uint16_t idx;              /* queue index (notify payload) */
  uintptr_t notify_addr;     /* pci: per-queue notify register */
  struct virtqueue *next_vq; /* dev's queue list (irq wake) */
};

/* one transport = one virtio bus (virtio-mmio via dtb, virtio-pci via
 * PCI scan on x86). int_ack acks AND reports pending device irq bits
 * (queue 0 = bit 0); config_read reads device config space. */
struct virtio_trans {
  const char *name;
  int (*dev_init)(struct virtio_dev *d, uint64_t feats);
  int (*queue_init)(struct virtio_dev *d, unsigned idx, struct virtqueue *q,
                    uint16_t qsize);
  void (*notify)(const struct virtqueue *q);
  uint32_t (*int_ack)(struct virtio_dev *d, uint32_t mask);
  void (*config_read)(const struct virtio_dev *d, unsigned off, void *buf,
                      unsigned len);
};

extern const struct virtio_trans virtio_mmio_trans, virtio_pci_trans;

/* first device with this id on any transport */
struct virtio_loc {
  const struct virtio_trans *trans;
  uintptr_t base;
  uint32_t irq; /* dtb irq (mmio) OR MSI-X vector (pci) */
  void *priv;   /* transport-private state */
};

int virtio_find(uint32_t devid, struct virtio_loc *loc);
int virtio_dev_init(struct virtio_dev *d, const struct virtio_loc *loc,
                    uint64_t feats);
int virtio_irq_init(struct virtio_dev *dev, uint32_t irq);
int virtio_queue_init(struct virtio_dev *d, unsigned idx, struct virtqueue *q,
                      uint16_t qsize);
/* shared by both transports: allocate + zero desc/avail/used rings */
int vq_alloc_rings(struct virtqueue *q, uint16_t size);
void virtio_notify(const struct virtqueue *q);
void virtio_config_read(const struct virtio_dev *d, unsigned off, void *buf,
                        unsigned len);
unsigned virtio_pci_count(void); /* virtio-pci devices (0 off x86) */

/* per-transport backends */
int virtio_mmio_find(uint32_t devid, struct virtio_loc *loc);
int virtio_pci_find(uint32_t devid, struct virtio_loc *loc);
void virtio_mmio_dump(struct console *con);
void virtio_pci_dump(struct console *con);

/* synchronous two-descriptor chain: req -> resp, waits for completion
 * (task ctx: sleeps on the queue waitq; boot ctx: bounded spin) */
int vq_xfer(struct virtqueue *q, void *req, uint32_t req_len, void *resp,
            uint32_t resp_cap, uint32_t *resp_len) MOOSK_MAY_BLOCK;

#endif /* VIRTIO_H */
} /* namespace virtio */
} /* namespace hal */
} /* namespace moos */
