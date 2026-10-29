/* Virtio-mmio transport (modern v2): discovery via dtb "virtio,mmio"
 * nodes, registers at dev->base (see virtio.h for the vmm offsets). */
#include <stdint.h>

#include "drivers/virtio/virtio.h"
#include "dtb.h"
#include "hal.h"
#include "mach.h"
#include "mm.h"
#include "moosk/moosk.h"
#include "printk.h"
#include "shell.h"
#include "util.h"
namespace moos {
namespace hal {
namespace virtio {

#define VIRTIO_MMIO_MAGIC 0x74726976u
#define VIRTIO_MMIO_VER_MODERN 2

/* register offsets (qemu include/standard-headers/linux/virtio_mmio.h) */
enum {
  VMM_MAGIC = 0x000,
  VMM_VERSION = 0x004,
  VMM_DEVID = 0x008,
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

struct find_arg {
  uint32_t devid;
  struct virtio_loc loc;
};

static void find_cb(const struct dtb_node *n, void *arg) {
  struct find_arg *a = (struct find_arg *)arg;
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
  a->loc.irq = irq_parse(dtb_get_prop(n, "interrupts"));
}

int virtio_mmio_find(uint32_t devid, struct virtio_loc *loc) {
  struct find_arg a = {
      .devid = devid,
      .loc = {NULL, 0, 0, NULL},
  };
  dtb_for_each_compatible(dtb_root(), "virtio,mmio", find_cb, &a);
  if (!a.loc.base)
    return MOOSK_ENODEV;
  a.loc.trans = &virtio_mmio_trans;
  /* field copy: struct copy vectorizes to a 16-byte store, loc is only
     8-aligned */
  loc->trans = a.loc.trans;
  loc->base = a.loc.base;
  loc->irq = a.loc.irq;
  return 0;
}

static void mmio_notify(const struct virtqueue *q);
static uint32_t mmio_int_ack(struct virtio_dev *d, uint32_t mask);
static void mmio_config_read(const struct virtio_dev *d, unsigned off,
                             void *buf, unsigned len);

static int mmio_dev_init(struct virtio_dev *d, uint64_t feats) {
  uintptr_t base = d->base;
  if (hal_read32(base + VMM_MAGIC) != VIRTIO_MMIO_MAGIC ||
      hal_read32(base + VMM_VERSION) != VIRTIO_MMIO_VER_MODERN)
    return MOOSK_EIO;
  d->devid = hal_read32(base + VMM_DEVID);
  if (!d->devid)
    return MOOSK_EIO;

  hal_write32(base + VMM_STATUS, 0); /* reset */
  hal_write32(base + VMM_STATUS, VIRTIO_S_ACKNOWLEDGE | VIRTIO_S_DRIVER);
  hal_write32(base + VMM_DRVFEATSEL, 0);
  hal_write32(base + VMM_DRVFEAT, (uint32_t)feats);
  hal_write32(base + VMM_DRVFEATSEL, 1);
  hal_write32(base + VMM_DRVFEAT, (uint32_t)(feats >> 32));
  hal_write32(base + VMM_STATUS,
              VIRTIO_S_ACKNOWLEDGE | VIRTIO_S_DRIVER | VIRTIO_S_FEATURES_OK);
  if (!(hal_read32(base + VMM_STATUS) & VIRTIO_S_FEATURES_OK))
    return MOOSK_EIO;
  return 0;
}

static int mmio_queue_init(struct virtio_dev *d, unsigned idx,
                           struct virtqueue *q, uint16_t qsize) {
  uintptr_t base = d->base;
  hal_write32(base + VMM_QSEL, idx);
  if (hal_read32(base + VMM_QNUMMAX) < qsize)
    return MOOSK_EIO;

  q->dev = d;
  q->idx = (uint16_t)idx;
  q->size = qsize;
  q->last_used = 0;
  q->desc = (struct virtq_desc *)mm_alloc(qsize * sizeof(*q->desc), 4096);
  q->avail = (volatile struct virtq_avail *)mm_alloc(4 + 2 * qsize + 2, 4096);
  q->used = (volatile struct virtq_used *)mm_alloc(4 + 8 * qsize + 2, 4096);
  if (!q->desc || !q->avail || !q->used)
    return MOOSK_EIO;
  memset((void *)q->desc, 0, qsize * sizeof(*q->desc));
  memset((void *)q->avail, 0, 4 + 2 * qsize + 2);
  memset((void *)q->used, 0, 4 + 8 * qsize + 2);

  hal_write32(base + VMM_QNUM, qsize);
  hal_write32(base + VMM_QDESC, (uint32_t)(uintptr_t)q->desc);
  hal_write32(base + VMM_QDESC + 4, 0);
  hal_write32(base + VMM_QAVAIL, (uint32_t)(uintptr_t)q->avail);
  hal_write32(base + VMM_QAVAIL + 4, 0);
  hal_write32(base + VMM_QUSED, (uint32_t)(uintptr_t)q->used);
  hal_write32(base + VMM_QUSED + 4, 0);
  hal_write32(base + VMM_QREADY, 1);
  hal_write32(base + VMM_STATUS, VIRTIO_S_ACKNOWLEDGE | VIRTIO_S_DRIVER |
                                     VIRTIO_S_FEATURES_OK | VIRTIO_S_DRIVER_OK);
  return 0;
}

static void mmio_notify(const struct virtqueue *q) {
  hal_write32(q->dev->base + VMM_QNOTIFY, q->idx);
}

static uint32_t mmio_int_ack(struct virtio_dev *d, uint32_t mask) {
  hal_write32(d->base + VMM_INTACK, mask);
  return mask;
}

static void mmio_config_read(const struct virtio_dev *d, unsigned off,
                             void *buf, unsigned len) {
  uint8_t *p = (uint8_t *)buf;
  for (unsigned i = 0; i < len; i++)
    p[i] = hal_read8(d->base + VMM_CONFIG + off + i);
}

static void dump_cb(const struct dtb_node *n, void *arg) {
  struct console *con = (struct console *)arg;
  const struct dtb_prop *reg = dtb_get_prop(n, "reg");
  if (!reg)
    return;
  uintptr_t base = (uintptr_t)dtb_prop_u64(reg, 0);
  uint32_t magic = hal_read32(base + VMM_MAGIC);
  uint32_t ver = hal_read32(base + VMM_VERSION);
  uint32_t devid =
      magic == VIRTIO_MMIO_MAGIC ? hal_read32(base + VMM_DEVID) : 0;
  sh_printf(con, "virtio: 0x%lx magic %08x version %u devid %u\n", base, magic, ver,
            devid);
}

void virtio_mmio_dump(struct console *con) {
  dtb_for_each_compatible(dtb_root(), "virtio,mmio", dump_cb, con);
}

const struct virtio_trans virtio_mmio_trans = {
    .name = "mmio",
    .dev_init = mmio_dev_init,
    .queue_init = mmio_queue_init,
    .notify = mmio_notify,
    .int_ack = mmio_int_ack,
    .config_read = mmio_config_read,
};
} /* namespace virtio */
} /* namespace hal */
} /* namespace moos */
