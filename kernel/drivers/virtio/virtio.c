#include <stdint.h>

#include "drivers/virtio/virtio.h"
#include "dtb.h"
#include "hal.h"
#include "mach.h"
#include "mm.h"
#include "printk.h"
#include "sched.h"
#include "shell.h"
#include "trap.h"
#include "util.h"

#define VIRTIO_MMIO_MAGIC 0x74726976u
#define VIRTIO_MMIO_VER_MODERN 2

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

#define VQ_DESC_F_NEXT 0x1u
#define VQ_DESC_F_WRITE 0x2u

struct find_arg {
  uint32_t devid;
  struct virtio_loc loc;
};

static struct waitq vq_wq; /* tasks waiting for queue completion */

static void find_cb(const struct dtb_node *n, void *arg) {
  struct find_arg *a = arg;
  if (a->loc.base)
    return;
  const struct dtb_prop *reg = dtb_get_prop(n, "reg");
  if (!reg)
    return;
  uintptr_t base = (uintptr_t)dtb_prop_u64(reg, 0);
  if (hal_read32(base + VMM_MAGIC) != VIRTIO_MMIO_MAGIC)
    return;
  if (hal_read32(base + VMM_VERSION) != VIRTIO_MMIO_VER_MODERN)
    return;
  if (hal_read32(base + VMM_DEVID) != a->devid)
    return;
  a->loc.base = base;
  a->loc.irq = mach_irq_parse(dtb_get_prop(n, "interrupts"));
}

int virtio_find(uint32_t devid, struct virtio_loc *loc) {
  struct find_arg a = {.devid = devid, .loc = {0, 0}};
  dtb_for_each_compatible(dtb_root(), "virtio,mmio", find_cb, &a);
  if (!a.loc.base)
    return -1;
  loc->base = a.loc.base; /* field copy: struct copy vectorizes to a
                             16-byte store, loc is only 8-aligned */
  loc->irq = a.loc.irq;
  return 0;
}

static void dump_cb(const struct dtb_node *n, void *arg) {
  (void)arg;
  const struct dtb_prop *reg = dtb_get_prop(n, "reg");
  if (!reg)
    return;
  uintptr_t base = (uintptr_t)dtb_prop_u64(reg, 0);
  uint32_t magic = hal_read32(base + VMM_MAGIC);
  uint32_t ver = hal_read32(base + VMM_VERSION);
  uint32_t devid =
      magic == VIRTIO_MMIO_MAGIC ? hal_read32(base + VMM_DEVID) : 0;
  printk("virtio: 0x%lx magic %08x version %u devid %u\n", base, magic, ver,
         devid);
}

static int cmd_virtio(int argc, char **argv) {
  (void)argc;
  (void)argv;
  dtb_for_each_compatible(dtb_root(), "virtio,mmio", dump_cb, NULL);
  return 0;
}
SHELL_CMD("virtio", "list virtio-mmio slots", cmd_virtio);

int virtio_dev_init(struct virtio_dev *d, uintptr_t base, uint64_t feats) {
  if (hal_read32(base + VMM_MAGIC) != VIRTIO_MMIO_MAGIC ||
      hal_read32(base + VMM_VERSION) != VIRTIO_MMIO_VER_MODERN)
    return -1;
  d->base = base;
  d->devid = hal_read32(base + VMM_DEVID);
  if (!d->devid)
    return -1;

  hal_write32(base + VMM_STATUS, 0); /* reset */
  hal_write32(base + VMM_STATUS, VIRTIO_S_ACKNOWLEDGE | VIRTIO_S_DRIVER);
  hal_write32(base + VMM_DRVFEATSEL, 0);
  hal_write32(base + VMM_DRVFEAT, (uint32_t)feats);
  hal_write32(base + VMM_DRVFEATSEL, 1);
  hal_write32(base + VMM_DRVFEAT, (uint32_t)(feats >> 32));
  hal_write32(base + VMM_STATUS,
              VIRTIO_S_ACKNOWLEDGE | VIRTIO_S_DRIVER | VIRTIO_S_FEATURES_OK);
  if (!(hal_read32(base + VMM_STATUS) & VIRTIO_S_FEATURES_OK))
    return -1;
  return 0;
}

int virtio_queue_init(struct virtio_dev *d, unsigned idx, struct virtqueue *q,
                      uint16_t qsize) {
  hal_write32(d->base + VMM_QSEL, idx);
  if (hal_read32(d->base + VMM_QNUMMAX) < qsize)
    return -1;

  q->dev = d;
  q->size = qsize;
  q->last_used = 0;
  q->desc = mm_alloc(qsize * sizeof(*q->desc), 4096);
  q->avail = mm_alloc(4 + 2 * qsize + 2, 4096);
  q->used = mm_alloc(4 + 8 * qsize + 2, 4096);
  if (!q->desc || !q->avail || !q->used)
    return -1;
  memset((void *)q->desc, 0, qsize * sizeof(*q->desc));
  memset((void *)q->avail, 0, 4 + 2 * qsize + 2);
  memset((void *)q->used, 0, 4 + 8 * qsize + 2);

  hal_write32(d->base + VMM_QNUM, qsize);
  hal_write32(d->base + VMM_QDESC, (uint32_t)(uintptr_t)q->desc);
  hal_write32(d->base + VMM_QDESC + 4, 0);
  hal_write32(d->base + VMM_QAVAIL, (uint32_t)(uintptr_t)q->avail);
  hal_write32(d->base + VMM_QAVAIL + 4, 0);
  hal_write32(d->base + VMM_QUSED, (uint32_t)(uintptr_t)q->used);
  hal_write32(d->base + VMM_QUSED + 4, 0);
  hal_write32(d->base + VMM_QREADY, 1);
  hal_write32(d->base + VMM_STATUS, VIRTIO_S_ACKNOWLEDGE | VIRTIO_S_DRIVER |
                                        VIRTIO_S_FEATURES_OK |
                                        VIRTIO_S_DRIVER_OK);
  return 0;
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
  q->avail->idx++;
  hal_fence_i();
  hal_write32(q->dev->base + VMM_QNOTIFY, 0);
  pr_dbg("virtio: notify req=%u\n", req_len);

  /* completion: sleep on the virtio irq (task ctx); boot ctx wfis */
  if (sched_started() && !sched_in_trap()) {
    hal_irq_disable();
    while (q->used->idx == q->last_used)
      sched_wait(&vq_wq);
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
  if (irq_dev)
    hal_write32(irq_dev->base + VMM_INTACK, 1); /* queue interrupt */
  sched_wake_all(&vq_wq);
}

int virtio_irq_init(struct virtio_dev *dev, uint32_t irq) {
  irq_dev = dev;
  trap_irq_register(irq, virtio_isr);
  mach_irq_enable(irq);
  return 0;
}
