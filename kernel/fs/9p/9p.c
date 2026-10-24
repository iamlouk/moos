/* 9P2000.L client over virtio-mmio. Synchronous, one op fid at a time.
 * Message ids follow the final 9P2000.L spec (QEMU hw/9pfs/9p.h):
 * Rlerror=7, Tlopen=12, Treaddir=40, plus the classic 9P2000 ids
 * (Tversion=100, Tattach=104, Twalk=110, Tread=116, Tclunk=120). */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "console.h"
#include "drivers/virtio/virtio.h"
#include "dtb.h"
#include "hal.h"
#include "printk.h"
#include "shell.h"
#include "util.h"

#define P9_MSIZE 8192
#define P9_ROOT_FID 0
#define P9_OP_FID 1
#define P9_NOFID 0xffffffffu

enum {
  P9_RLERROR = 7,
  P9_TLOPEN = 12,
  P9_RLOPEN = 13,
  P9_TREADDIR = 40,
  P9_RREADDIR = 41,
  P9_TVERSION = 100,
  P9_RVERSION = 101,
  P9_TATTACH = 104,
  P9_RATTACH = 105,
  P9_TWALK = 110,
  P9_RWALK = 111,
  P9_TREAD = 116,
  P9_RREAD = 117,
  P9_TCLUNK = 120,
  P9_RCLUNK = 121,
};

/* linux open flags used by 9P2000.L Tlopen */
#define O_RDONLY 0x00000000u
#define O_DIRECTORY 0x00010000u

#define VMM_CONFIG 0x100

static struct virtio_dev dev;
static struct virtqueue vq;
static bool mounted;
static char mount_tag[32];

static uint8_t tbuf[P9_MSIZE] __attribute__((aligned(8)));
static uint8_t rbuf[P9_MSIZE] __attribute__((aligned(8)));

/* ---- little-endian encode (into tbuf) / decode (from rbuf) ---- */
static size_t toff;

/* volatile byte stores: the compiler must not merge these into
   wider (alignment-strict) stores, tbuf is written at offset 7+ */
static volatile uint8_t *tcur(void) {
  return (volatile uint8_t *)(tbuf + toff);
}

static void w16(uint16_t v) {
  volatile uint8_t *p = tcur();
  p[0] = (uint8_t)v;
  p[1] = (uint8_t)(v >> 8);
  toff += 2;
}

static void w32(uint32_t v) {
  volatile uint8_t *p = tcur();
  for (unsigned i = 0; i < 4; i++)
    p[i] = (uint8_t)(v >> (8 * i));
  toff += 4;
}

static void w64(uint64_t v) {
  volatile uint8_t *p = tcur();
  for (unsigned i = 0; i < 8; i++)
    p[i] = (uint8_t)(v >> (8 * i));
  toff += 8;
}

static void wstr(const char *s) {
  uint16_t len = (uint16_t)strlen(s);
  w16(len);
  volatile uint8_t *p = tcur();
  for (uint16_t i = 0; i < len; i++)
    p[i] = (uint8_t)s[i];
  toff += len;
}

/* volatile byte reads: response fields are at unaligned offsets */
static uint8_t rb(size_t off) { return ((const volatile uint8_t *)rbuf)[off]; }

static uint16_t r16(size_t off) {
  return (uint16_t)(rb(off) | (rb(off + 1) << 8));
}

static uint32_t r32(size_t off) {
  uint32_t v = 0;
  for (unsigned i = 0; i < 4; i++)
    v |= (uint32_t)rb(off + i) << (8 * i);
  return v;
}

static uint64_t r64(size_t off) {
  uint64_t v = 0;
  for (unsigned i = 0; i < 8; i++)
    v |= (uint64_t)rb(off + i) << (8 * i);
  return v;
}

/* ---- rpc: send tbuf, expect reply type == req + 1 ---- */
static int p9_rpc(uint8_t type) {
  uint32_t total = (uint32_t)toff;
  volatile uint8_t *p = tbuf;
  p[0] = (uint8_t)total;
  p[1] = (uint8_t)(total >> 8);
  p[2] = (uint8_t)(total >> 16);
  p[3] = (uint8_t)(total >> 24);
  p[4] = type;
  p[5] = 0; /* tag */
  p[6] = 0;

  uint32_t rl;
  if (vq_xfer(&vq, tbuf, toff, rbuf, P9_MSIZE, &rl))
    return -1;

  uint32_t rsize = r32(0);
  uint8_t rtype = rbuf[4];
  if (rsize < 7 || rsize > P9_MSIZE) {
    pr_err("9p: bad rsize %u (type %u)\n", rsize, rtype);
    return -1;
  }
  if (rtype == P9_RLERROR) {
    pr_err("9p: server error code %u\n", r32(7));
    return -1;
  }
  if (rtype != type + 1) {
    pr_err("9p: bad reply %u for T%u\n", rtype, type);
    return -1;
  }
  pr_dbg("9p: T%u -> R%u size %u\n", type, rtype, rsize);
  return 0;
}

/* walk root -> newfid along path ("" or "/" = root itself) */
static int p9_walk(const char *path, uint32_t newfid) {
  char comps[16][28];
  unsigned n = 0;

  while (*path == '/')
    path++;
  while (*path) {
    const char *s = path;
    while (*path && *path != '/')
      path++;
    size_t len = (size_t)(path - s);
    if (n >= 16 || len >= sizeof(comps[0]))
      return -1;
    memcpy(comps[n], s, len);
    comps[n][len] = 0;
    n++;
    while (*path == '/')
      path++;
  }

  toff = 7;
  w32(P9_ROOT_FID);
  w32(newfid);
  w16((uint16_t)n);
  for (unsigned i = 0; i < n; i++)
    wstr(comps[i]);
  return p9_rpc(P9_TWALK);
}

static int p9_lopen(uint32_t fid, uint32_t flags) {
  toff = 7;
  w32(fid);
  w32(flags);
  return p9_rpc(P9_TLOPEN);
}

static int p9_read(uint32_t fid, uint64_t off, uint32_t count, uint32_t *out) {
  toff = 7;
  w32(fid);
  w64(off);
  w32(count);
  if (p9_rpc(P9_TREAD))
    return -1;
  *out = r32(7);
  return 0;
}

/* Treaddir: Rreaddir = count[4] + records qid[13] cookie[8] type[1] name[s] */
static int p9_readdir(uint32_t fid, uint64_t off, uint32_t count,
                      uint32_t *out) {
  toff = 7;
  w32(fid);
  w64(off);
  w32(count);
  if (p9_rpc(P9_TREADDIR))
    return -1;
  *out = r32(7);
  return 0;
}

static int p9_clunk(uint32_t fid) {
  toff = 7;
  w32(fid);
  return p9_rpc(P9_TCLUNK);
}

/* ---- commands ---- */
static struct virtio_loc loc;

static int p9_mount(void) {
  if (mounted)
    return 0;
  if (virtio_find(VIRTIO_DEVID_9P, &loc)) {
    pr_err("mount: no virtio-9p device\n");
    return -1;
  }
  if (virtio_dev_init(&dev, loc.base,
                      VIRTIO_F_VERSION_1 | VIRTIO_9P_F_MOUNT_TAG)) {
    pr_err("mount: device init failed\n");
    return -1;
  }
  if (virtio_irq_init(&dev, loc.irq)) {
    pr_err("mount: irq init failed\n");
    return -1;
  }
  if (virtio_queue_init(&dev, 0, &vq, 8)) {
    pr_err("mount: queue init failed\n");
    return -1;
  }

  /* mount tag from config space */
  uint32_t tl = hal_read16(loc.base + VMM_CONFIG);
  if (tl > sizeof(mount_tag) - 1)
    tl = sizeof(mount_tag) - 1;
  for (uint32_t i = 0; i < tl; i++)
    mount_tag[i] = (char)hal_read8(loc.base + VMM_CONFIG + 2 + i);
  mount_tag[tl] = 0;

  toff = 7;
  w32(P9_MSIZE);
  wstr("9P2000.L");
  if (p9_rpc(P9_TVERSION))
    return -1;

  toff = 7;
  w32(P9_ROOT_FID);
  w32(P9_NOFID);
  wstr("guest");
  wstr("");      /* aname: whole export */
  w32(P9_NOFID); /* n_uname */
  if (p9_rpc(P9_TATTACH))
    return -1;

  mounted = true;
  printk("mount: %s\n", mount_tag);
  return 0;
}

static int cmd_mount(int argc, char **argv) {
  (void)argc;
  (void)argv;
  if (mounted) {
    printk("mount: already mounted as '%s'\n", mount_tag);
    return 0;
  }
  return p9_mount();
}
SHELL_CMD("mount", "mount the virtio-9p share", cmd_mount);

void fs9p_auto_mount(const struct dtb_node *root) {
  const struct dtb_node *chosen = dtb_get_child(root, "chosen");
  const struct dtb_prop *p =
      chosen ? dtb_get_prop(chosen, "moos,default-mount") : NULL;
  if (!p)
    return; /* boot dtb says nothing, mount manually */
  p9_mount();
}

static int cmd_ls(int argc, char **argv) {
  const char *path = argc > 1 ? argv[1] : "";
  if (!mounted) {
    pr_err("ls: not mounted, run 'mount' first\n");
    return -1;
  }
  if (p9_walk(path, P9_OP_FID)) {
    pr_err("ls: walk '%s' failed\n", path);
    return -1;
  }
  if (p9_lopen(P9_OP_FID, O_RDONLY | O_DIRECTORY)) {
    pr_err("ls: lopen '%s' failed\n", path);
    goto out;
  }

  /* records: qid[13] cookie[8] type[1] name[s]; cookie drives iteration */
  uint64_t off = 0;
  for (;;) {
    uint32_t n;
    if (p9_readdir(P9_OP_FID, off, 2048, &n)) {
      pr_err("ls: readdir failed\n");
      break;
    }
    if (!n)
      break;
    size_t i = 0;
    uint64_t next = off;
    while (i + 22 + 2 <= n) {
      uint16_t nl = r16(7 + 4 + i + 22);
      if (i + 22 + 2 + nl > n)
        break;
      char name[256];
      if (nl > sizeof(name) - 1)
        nl = sizeof(name) - 1;
      for (uint16_t k = 0; k < nl; k++)
        name[k] = (char)rb(7 + 4 + i + 24 + k);
      name[nl] = 0;
      printk("%s\n", name);
      next = r64(7 + 4 + i + 13); /* cookie of this record */
      i += 22 + 2 + nl;
    }
    off = next;
  }

out:
  p9_clunk(P9_OP_FID);
  return 0;
}
SHELL_CMD("ls", "list a directory on the share", cmd_ls);

static int cmd_cat(int argc, char **argv) {
  if (argc < 2) {
    pr_err("cat: need a path\n");
    return -1;
  }
  if (!mounted) {
    pr_err("cat: not mounted, run 'mount' first\n");
    return -1;
  }
  if (p9_walk(argv[1], P9_OP_FID)) {
    pr_err("cat: walk '%s' failed\n", argv[1]);
    return -1;
  }
  if (p9_lopen(P9_OP_FID, O_RDONLY)) {
    pr_err("cat: lopen '%s' failed\n", argv[1]);
    goto out;
  }

  uint64_t off = 0;
  for (;;) {
    uint32_t n;
    if (p9_read(P9_OP_FID, off, 2048, &n)) {
      pr_err("cat: read failed\n");
      break;
    }
    if (!n)
      break;
    for (uint32_t i = 0; i < n; i++)
      console_putc((char)rb(7 + 4 + i));
    off += n;
  }

out:
  p9_clunk(P9_OP_FID);
  return 0;
}
SHELL_CMD("cat", "print a file on the share", cmd_cat);
