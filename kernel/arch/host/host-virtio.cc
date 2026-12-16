/* host-virtio.cc — the emulated virtio-mmio 9p device (host runner's --9p
 * option). Register file at HOSTBM_VIRTIO_BASE, modern v2, device id 9. The
 * 9P2000.L protocol itself is served by the CLI process (host/p9srv.rs,
 * vendored from ~/dev/projects/050-9p-fs) via the moos_host_p9_rpc FFI: on a
 * QNOTIFY write this model walks the avail ring, hands the request descriptor
 * to the server, writes the reply into the writeable descriptor, updates the
 * used ring and raises the device IRQ. Guest physical == host address, so
 * the rings and buffers are accessed directly. The kernel's EXISTING
 * virtio-mmio + 9p client driver (same as QEMU's transport slot 0) drives
 * it — no special kernel driver. */
#include <stdint.h>
#include <string.h>

#include "host-harts.hh"

/* implemented in host/p9srv.rs (linked into the CLI binary) */
extern "C" long moos_host_p9_rpc(const void *req, uint32_t req_len, void *resp,
                                 uint32_t resp_cap);
extern "C" uint32_t moos_host_p9_tag(void *buf, uint32_t cap);

/* virtio-mmio register offsets (linux virtio_mmio.h) */
enum : uintptr_t {
  V9_MAGIC = 0x000,
  V9_VERSION = 0x004,
  V9_DEVID = 0x008,
  V9_DEVFEAT = 0x010,
  V9_DEVFEATSEL = 0x014,
  V9_DRVFEAT = 0x020,
  V9_DRVFEATSEL = 0x024,
  V9_QSEL = 0x030,
  V9_QNUMMAX = 0x034,
  V9_QNUM = 0x038,
  V9_QREADY = 0x044,
  V9_QNOTIFY = 0x050,
  V9_INTSTATUS = 0x060,
  V9_INTACK = 0x064,
  V9_STATUS = 0x070,
  V9_QDESC = 0x080, /* 64-bit: two 32-bit halves at +0 and +4 */
  V9_QAVAIL = 0x090,
  V9_QUSED = 0x0a0,
  V9_CONFIG = 0x100,
};

#define V9_MAGIC_VAL 0x74726976u
#define V9_VERSION_MODERN 2u
#define V9_DEVID_9P 9u
#define V9_QNUM_MAX 128u
#define V9_FEAT_MOUNT_TAG (1u << 0)    /* sel 0 */
#define V9_FEAT_VERSION_1 (1ull << 32) /* sel 1 */
#define V9_INT_USED 0x1u

/* split virtqueue descriptor flags (mirror of kernel virtio.hh) */
#define VQ_DESC_F_NEXT 0x1u
#define VQ_DESC_F_WRITE 0x2u

struct vq_desc {
  uint64_t addr;
  uint32_t len;
  uint16_t flags;
  uint16_t next;
};
struct vq_avail {
  uint16_t flags, idx;
  uint16_t ring[];
};
struct vq_used_elem {
  uint32_t id, len;
};
struct vq_used {
  uint16_t flags, idx;
  struct vq_used_elem ring[];
};

/* one virtqueue (the 9p device has exactly queue 0) */
static struct {
  uint32_t qsel, qnum, qready;
  uint32_t drvfeatsel, devfeatsel;
  uint64_t qdesc, qavail, qused; /* guest-physical ring addresses */
  uint32_t status, intstatus;
  uint16_t avail_idx, used_idx; /* host-side shadow of the ring indices */
  char tag[64];
  uint32_t tag_len;
} v9;

static bool v9_used = false;

static void v9_reset(void) {
  bool active = v9_used;
  memset(&v9, 0, sizeof(v9));
  v9_used = active;
  v9.tag_len = moos_host_p9_tag(v9.tag, sizeof(v9.tag));
}

/* process all pending avail entries of queue `qsel` */
static void v9_pump(void) {
  if (!v9.qready || !v9.qdesc || !v9.qavail || !v9.qused || !v9.qnum)
    return;
  volatile struct vq_desc *desc =
      (volatile struct vq_desc *)(uintptr_t)v9.qdesc;
  volatile struct vq_avail *avail =
      (volatile struct vq_avail *)(uintptr_t)v9.qavail;
  volatile struct vq_used *used =
      (volatile struct vq_used *)(uintptr_t)v9.qused;
  uint16_t size = (uint16_t)v9.qnum;
  while (v9.avail_idx != avail->idx) {
    uint16_t head = avail->ring[v9.avail_idx % size];
    /* walk the chain: first device-readable desc = request, first
     * device-writable desc = response (the kernel's vq_xfer uses exactly
     * desc[0]=req F_NEXT, desc[1]=resp F_WRITE) */
    const void *req = NULL;
    uint32_t req_len = 0;
    void *resp = NULL;
    uint32_t resp_cap = 0;
    for (uint16_t i = head;;) {
      volatile struct vq_desc *d = &desc[i];
      if (d->flags & VQ_DESC_F_WRITE) {
        if (!resp) {
          resp = (void *)(uintptr_t)d->addr;
          resp_cap = d->len;
        }
      } else if (!req) {
        req = (const void *)(uintptr_t)d->addr;
        req_len = d->len;
      }
      if (!(d->flags & VQ_DESC_F_NEXT))
        break;
      i = d->next;
      if (i >= size)
        break; /* corrupt chain: stop */
    }
    long n = -5; /* -EIO */
    if (req && resp)
      n = moos_host_p9_rpc(req, req_len, resp, resp_cap);
    uint32_t wlen = n > 0 ? (uint32_t)n : 0;
    used->ring[v9.used_idx % size].id = head;
    used->ring[v9.used_idx % size].len = wlen;
    __asm__ volatile("" ::: "memory");
    v9.used_idx++;
    used->idx = v9.used_idx;
    __asm__ volatile("" ::: "memory");
    v9.avail_idx++;
    v9.intstatus |= V9_INT_USED;
  }
  if (v9.intstatus & V9_INT_USED) {
    struct hostbm_hart *h = hostbm_hart_self();
    if (h)
      moos_host_bm_raise_irq(h->id, HOSTBM_VIRTIO_IRQ);
  }
}

bool hostbm_virtio_read(uintptr_t off, unsigned width, uint64_t *val) {
  uint32_t v = 0;
  switch (off) {
  case V9_MAGIC:
    v = V9_MAGIC_VAL;
    break;
  case V9_VERSION:
    v = V9_VERSION_MODERN;
    break;
  case V9_DEVID:
    v = V9_DEVID_9P;
    break;
  case V9_DEVFEAT:
    v = v9.devfeatsel == 0 ? V9_FEAT_MOUNT_TAG
                           : (uint32_t)(V9_FEAT_VERSION_1 >> 32);
    break;
  case V9_QNUMMAX:
    v = V9_QNUM_MAX;
    break;
  case V9_QNUM:
    v = v9.qnum;
    break;
  case V9_QREADY:
    v = v9.qready;
    break;
  case V9_INTSTATUS:
    v = v9.intstatus;
    break;
  case V9_STATUS:
    v = v9.status;
    break;
  default:
    if (off >= V9_CONFIG) {
      /* config space: u16 tag length, then the tag bytes */
      uintptr_t c = off - V9_CONFIG;
      if (c < 2)
        v = (uint32_t)(v9.tag_len >> (8 * c)) & 0xffu;
      else if (c - 2 < v9.tag_len)
        v = (uint8_t)v9.tag[c - 2];
      else
        v = 0;
      *val = v;
      return true;
    }
    return false;
  }
  *val = v;
  return true;
}

bool hostbm_virtio_write(uintptr_t off, unsigned width, uint64_t val) {
  uint32_t v = (uint32_t)val;
  switch (off) {
  case V9_DEVFEATSEL:
    v9.devfeatsel = v;
    return true;
  case V9_DRVFEATSEL:
    v9.drvfeatsel = v;
    return true;
  case V9_DRVFEAT:
    return true; /* accepted; FEATURES_OK is just echoed via STATUS */
  case V9_QSEL:
    v9.qsel = v;
    return true;
  case V9_QNUM:
    v9.qnum = v;
    return true;
  case V9_QREADY:
    v9.qready = v;
    return true;
  case V9_STATUS:
    v9.status = v;
    if (v == 0)
      v9_reset(); /* device reset */
    return true;
  case V9_INTACK:
    v9.intstatus &= ~v;
    return true;
  case V9_QNOTIFY:
    v9_pump();
    return true;
  default:
    break;
  }
  /* 64-bit ring addresses arrive as two 32-bit halves (low at +0, high at +4)
   */
  if (off == V9_QDESC || off == V9_QDESC + 4 || off == V9_QAVAIL ||
      off == V9_QAVAIL + 4 || off == V9_QUSED || off == V9_QUSED + 4) {
    uint64_t *slot =
        off == V9_QDESC || off == V9_QDESC + 4
            ? &v9.qdesc
            : (off == V9_QAVAIL || off == V9_QAVAIL + 4 ? &v9.qavail
                                                        : &v9.qused);
    if ((off & 4) == 0)
      *slot = (*slot & 0xffffffff00000000ull) | v;
    else
      *slot = (*slot & 0xffffffffull) | ((uint64_t)v << 32);
    return true;
  }
  return false;
}

/* called once from hostbm device init when the DTB selected the 9p device */
void hostbm_virtio_init(void) {
  v9_used = true;
  v9_reset();
}

bool hostbm_virtio_active(void) { return v9_used; }
