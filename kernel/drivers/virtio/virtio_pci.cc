/* Virtio-pci modern transport (x86): PCI bus scan over I/O port config
 * cycles, virtio 1.0 common-config BARs, MSI-X vectors for irqs.
 * There is no virtio-mmio on x86 QEMU machines — everything is PCI.
 * This driver is only ever config-enabled on x86_64 (dhall drivers.*);
 * compiling it anywhere else is a config mistake. */
#if !defined(__x86_64__)
#error                                                                         \
    "virtio_pci is x86_64-only — disable drivers.virtio_pci in the dhall config"
#endif
#include <stdint.h>

#include "drivers/virtio/virtio.hh"
#include "hal.hh"
#include "mm.hh"
#include "moosk/alloc.hh"
#include "moosk/moosk.hh"
#include "moosk/string.hh"
#include "printk.hh"
#include "shell.hh"
namespace moos {
namespace hal {
namespace virtio {

#define PCI_ADDR 0xCF8
#define PCI_DATA 0xCFC

#define PCI_CMD_IO 0x01
#define PCI_CMD_MEM 0x02
#define PCI_CMD_MASTER 0x04

#define PCI_VENDOR 0x00
#define PCI_DEVICE 0x02
#define PCI_STATUS 0x06 /* bit 4: capabilities list */
#define PCI_COMMAND 0x04
#define PCI_CAP_PTR 0x34
#define PCI_BAR0 0x10

#define PCI_VENDOR_VIRTIO 0x1AF4
#define VIRTIO_PCI_DEV_BASE 0x1040 /* device id = base + virtio device id */
#define X86_LAPIC_BASE 0xFEE00000
#define MSI_VEC_LAST 0xF0 /* highest LAPIC vector handed out */
#define VIRTIO_QUEUE_SIZE_MAX 1024

/* bdf = bus<<8 | dev<<3 | fn, matching pci_addr's bdf<<8 config encoding */
#define PCI_BDF_SHIFT 8
#define PCI_CONFIG_ENABLE 0x80000000u
#define PCI_BDF_BUS(bdf) ((uint16_t)((bdf) >> PCI_BDF_SHIFT))
#define PCI_BDF_DEV(bdf) ((uint16_t)(((bdf) >> 3) & 0x1F))
#define PCI_BDF_FN(bdf) ((uint16_t)((bdf) & 7))
#define PCI_BUS0_BDFS 256 /* bus 0: 32 devs x 8 fns */
#define VIRTIO_PCI_DEV_ID_MAX                                                  \
  0x3F /* highest virtio id above VIRTIO_PCI_DEV_BASE */

#define PCI_CAP_VNDR 0x09
#define PCI_CAP_MSIX 0x11

/* virtio vendor-cap cfg types */
#define VIRTIO_PCI_CAP_COMMON 1
#define VIRTIO_PCI_CAP_NOTIFY 2
#define VIRTIO_PCI_CAP_ISR 3
#define VIRTIO_PCI_CAP_DEVICE 4

/* per-device transport state */
struct pci_state {
  uint16_t bdf;
  uintptr_t common; /* common cfg */
  uintptr_t notify; /* notify region base */
  uint32_t notify_mult;
  uintptr_t isr;
  uintptr_t devcfg;
  uintptr_t msix;   /* MSI-X table */
  uint8_t msix_vec; /* LAPIC vector */
};

/* virtio_pci_common_cfg (virtio 1.0 spec, 4-byte layout) */
struct vpc_common {
  uint32_t device_feature_select;
  uint32_t device_feature;
  uint32_t driver_feature_select;
  uint32_t driver_feature;
  uint16_t config_msix_vector;
  uint16_t num_queues;
  uint8_t status;
  uint8_t config_generation;
  uint16_t queue_select;
  uint16_t queue_size;
  uint16_t queue_msix_vector;
  uint16_t queue_enable;
  uint16_t queue_notify_off;
  uint64_t queue_desc;
  uint64_t queue_avail;
  uint64_t queue_used;
} __attribute__((packed));

static uint32_t pci_addr(uint16_t bdf, uint8_t off) {
  return PCI_CONFIG_ENABLE | ((uint32_t)bdf << PCI_BDF_SHIFT) | off;
}

static uint32_t pci_read32(uint16_t bdf, uint8_t off) {
  hal_out32(PCI_ADDR, pci_addr(bdf, off & 0xFC));
  return hal_in32(PCI_DATA + (off & 3));
}
static uint16_t pci_read16(uint16_t bdf, uint8_t off) {
  hal_out32(PCI_ADDR, pci_addr(bdf, off & 0xFC));
  return hal_in16((uint16_t)(PCI_DATA + (off & 2)));
}
static uint8_t pci_read8(uint16_t bdf, uint8_t off) {
  hal_out32(PCI_ADDR, pci_addr(bdf, off & 0xFC));
  return hal_in8((uint16_t)(PCI_DATA + (off & 3)));
}
static void pci_write16(uint16_t bdf, uint8_t off, uint16_t v) {
  hal_out32(PCI_ADDR, pci_addr(bdf, off & 0xFC));
  hal_out16((uint16_t)(PCI_DATA + (off & 2)), v);
}

/* decode a BAR: MMIO base is used directly (identity map covers it),
 * I/O BARs return their port number in the low 32 bits with is_io set */
static uintptr_t bar_decode(uint16_t bdf, uint8_t bar, bool *is_io) {
  uint32_t lo = pci_read32(bdf, (uint8_t)(PCI_BAR0 + bar * 4));
  if (lo & 1) { /* I/O space */
    *is_io = true;
    return lo & ~0x3;
  }
  *is_io = false;
  uintptr_t base = lo & ~0xF;
  if (lo & 4) /* 64-bit BAR: high dword from the next BAR */
    base |= (uint64_t)pci_read32(bdf, (uint8_t)(PCI_BAR0 + bar * 4 + 4)) << 32;
  return base;
}

/* MSI-X: enable, program entry 0 -> one LAPIC vector */
static int msix_setup(struct pci_state *st, uint16_t bdf) {
  uint8_t ptr = pci_read8(bdf, PCI_CAP_PTR);
  while (ptr) {
    if (pci_read8(bdf, ptr) == PCI_CAP_MSIX) {
      uint16_t ctrl = pci_read16(bdf, ptr + 2);
      uint32_t tbl = pci_read32(bdf, ptr + 4); /* bar | offset>>4 */
      bool is_io = false;
      uintptr_t base = bar_decode(bdf, tbl & 7, &is_io);
      if (is_io)
        return MOOSK_EIO; /* qemu puts the table in an mmio bar */
      st->msix = base + (tbl & ~7u);
      /* enable MSI-X, function mask off */
      pci_write16(bdf, ptr + 2, (uint16_t)((ctrl | 0x8000) & ~0x4000));
      /* entry 0: mask, set addr/data, unmask */
      uint32_t *entry = (uint32_t *)st->msix;
      entry[3] = 0x1;            /* vector control: masked */
      entry[0] = X86_LAPIC_BASE; /* msg addr: local apic 0 */
      entry[1] = 0;
      entry[2] = st->msix_vec; /* msg data: vector */
      entry[3] = 0x0;          /* unmask */
      return 0;
    }
    ptr = pci_read8(bdf, ptr + 1);
  }
  return MOOSK_ENODEV;
}

/* walk vendor caps, map regions, enable the device, arm MSI-X */
/* st is calloc'd fresh by the caller (and msix_vec is assigned there:
 * do NOT memset here) */
static int pci_probe(struct pci_state *st, uint16_t bdf) {
  st->bdf = bdf;

  if (!(pci_read16(bdf, PCI_STATUS) & 0x10))
    return MOOSK_ENODEV; /* no cap list -> no modern virtio */

  uint8_t ptr = pci_read8(bdf, PCI_CAP_PTR);
  while (ptr) {
    if (pci_read8(bdf, ptr) == PCI_CAP_VNDR) {
      uint8_t type = pci_read8(bdf, ptr + 3);
      uint8_t bar = pci_read8(bdf, ptr + 4);
      uint32_t off = pci_read32(bdf, ptr + 8);
      bool is_io = false;
      uintptr_t base = bar_decode(bdf, bar, &is_io);
      if (is_io)
        continue; /* qemu uses mmio bars for the modern regions */
      switch (type) {
      case VIRTIO_PCI_CAP_COMMON:
        st->common = base + off;
        break;
      case VIRTIO_PCI_CAP_NOTIFY:
        st->notify = base + off;
        st->notify_mult = pci_read32(bdf, ptr + 16);
        break;
      case VIRTIO_PCI_CAP_ISR:
        st->isr = base + off;
        break;
      case VIRTIO_PCI_CAP_DEVICE:
        st->devcfg = base + off;
        break;
      default:
        break; /* 5 pci-common, 0 unknown: ignore */
      }
    }
    ptr = pci_read8(bdf, ptr + 1);
  }
  if (!st->common || !st->notify || !st->isr || !st->devcfg)
    return MOOSK_ENODEV;

  /* bus master + mem space */
  pci_write16(
      bdf, PCI_COMMAND,
      (uint16_t)(pci_read16(bdf, PCI_COMMAND) | PCI_CMD_MEM | PCI_CMD_MASTER));

  return msix_setup(st, bdf);
}

static uint8_t next_vec = hal::vec_msi;

int virtio_pci_find(uint32_t devid, struct virtio_loc *loc) {
  for (uint16_t bdf = 0; bdf < PCI_BUS0_BDFS; bdf++) {
    if (pci_read16(bdf, PCI_VENDOR) != PCI_VENDOR_VIRTIO)
      continue;
    if (pci_read16(bdf, PCI_DEVICE) != VIRTIO_PCI_DEV_BASE + devid)
      continue;
    if (next_vec > MSI_VEC_LAST)
      return MOOSK_ENODEV; /* vectors exhausted */
    struct pci_state *st = (struct pci_state *)calloc(1, sizeof(*st));
    if (!st)
      return MOOSK_ENOMEM;
    st->msix_vec = next_vec++;
    if (pci_probe(st, bdf)) {
      mm_free(st);
      return MOOSK_ENODEV;
    }
    loc->trans = &virtio_pci_trans;
    loc->base = bdf;
    loc->irq = st->msix_vec;
    loc->priv = st;
    return 0;
  }
  return MOOSK_ENODEV;
}

static volatile struct vpc_common *cmm(const struct virtio_dev *d) {
  return (volatile struct vpc_common *)((struct pci_state *)d->priv)->common;
}

static int pci_dev_init(struct virtio_dev *d, uint64_t feats) {
  volatile struct vpc_common *c = cmm(d);
  struct pci_state *st = (struct pci_state *)d->priv;
  d->devid = (uint32_t)(pci_read16(st->bdf, PCI_DEVICE) - VIRTIO_PCI_DEV_BASE);

  c->status = 0; /* reset */
  c->status = VIRTIO_S_ACKNOWLEDGE | VIRTIO_S_DRIVER;
  c->driver_feature_select = 0;
  c->driver_feature = (uint32_t)feats;
  c->driver_feature_select = 1;
  c->driver_feature = (uint32_t)(feats >> 32);
  c->config_msix_vector = 0; /* MSI-X vector index (not LAPIC vector) */
  c->status |= VIRTIO_S_FEATURES_OK;
  if (!(c->status & VIRTIO_S_FEATURES_OK))
    return MOOSK_EIO;
  return 0;
}

static int pci_queue_init(struct virtio_dev *d, unsigned idx,
                          struct virtqueue *q, uint16_t qsize) {
  volatile struct vpc_common *c = cmm(d);
  struct pci_state *st = (struct pci_state *)d->priv;

  c->queue_select = (uint16_t)idx;
  uint16_t size = c->queue_size; /* RO on pci: use the device's size */
  if (!size || size > VIRTIO_QUEUE_SIZE_MAX)
    return MOOSK_EIO;
  /* callers size their descriptor use by qsize (vkbd posts one buffer per
   * slot, vq_xfer uses desc 0+1): a smaller device queue would overflow the
   * rings — same rule as the mmio transport's QNUMMAX check */
  if (size < qsize)
    return MOOSK_EIO;

  q->dev = d;
  q->idx = (uint16_t)idx;
  q->size = size;
  q->last_used = 0;
  q->notify_addr = st->notify + st->notify_mult * c->queue_notify_off;
  if (vq_alloc_rings(q, size))
    return MOOSK_EIO;

  c->queue_desc = (uintptr_t)q->desc;
  c->queue_avail = (uintptr_t)q->avail;
  c->queue_used = (uintptr_t)q->used;
  c->queue_msix_vector = 0; /* MSI-X vector index */
  c->queue_enable = 1;
  c->status |= VIRTIO_S_DRIVER_OK;
  return 0;
}

static void pci_notify(const struct virtqueue *q) {
  hal_write32(q->notify_addr, q->idx);
}

static uint32_t pci_int_ack(struct virtio_dev *d, uint32_t mask) {
  (void)mask;
  struct pci_state *st = (struct pci_state *)d->priv;
  return hal_read8(st->isr) & 1; /* reading acks the interrupt */
}

static void pci_config_read(const struct virtio_dev *d, unsigned off, void *buf,
                            unsigned len) {
  struct pci_state *st = (struct pci_state *)d->priv;
  uint8_t *p = (uint8_t *)buf;
  for (unsigned i = 0; i < len; i++)
    p[i] = hal_read8(st->devcfg + off + i);
}

const struct virtio_trans virtio_pci_trans = {
    .name = "pci",
    .dev_init = pci_dev_init,
    .queue_init = pci_queue_init,
    .notify = pci_notify,
    .int_ack = pci_int_ack,
    .config_read = pci_config_read,
};

static bool is_virtio(uint16_t bdf) {
  uint16_t dev = pci_read16(bdf, PCI_DEVICE);
  return pci_read16(bdf, PCI_VENDOR) == PCI_VENDOR_VIRTIO &&
         dev >= VIRTIO_PCI_DEV_BASE &&
         dev <= VIRTIO_PCI_DEV_BASE + VIRTIO_PCI_DEV_ID_MAX;
}

void virtio_pci_dump(struct console *con) {
  for (uint16_t bdf = 0; bdf < PCI_BUS0_BDFS; bdf++)
    if (is_virtio(bdf))
      sh_printf(con, "virtio: pci %02x:%02x.%u devid %u\n", PCI_BDF_BUS(bdf),
                PCI_BDF_DEV(bdf), PCI_BDF_FN(bdf),
                (uint32_t)(pci_read16(bdf, PCI_DEVICE) - VIRTIO_PCI_DEV_BASE));
}

unsigned virtio_pci_count(void) {
  unsigned n = 0;
  for (uint16_t bdf = 0; bdf < PCI_BUS0_BDFS; bdf++)
    if (is_virtio(bdf))
      n++;
  return n;
}

} /* namespace virtio */
} /* namespace hal */
} /* namespace moos */
