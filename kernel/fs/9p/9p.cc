/* 9P2000.L client over virtio-mmio, mounted via the kernel VFS.
 * Synchronous RPCs serialized by a sched-friendly lock; one fid per
 * open file (fid table), errors as negative linux errnos.
 * Message ids follow the final 9P2000.L spec (linux net/9p/protocol.h):
 * Tlopen=12, Tlcreate=14, Tgetattr=24, Tmkdir=72, Treaddir=40, plus the
 * classic 9P2000 ids (Tversion=100, Tattach=104, Twalk=110, Tread=116,
 * Twrite=118, Tclunk=120). */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "console.hh"
#include "drivers/virtio/virtio.hh"
#include "dtb.hh"
#include "hal.hh"
#include "mm.hh"
#include "moosk/alloc.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "util.hh"
#include "vfs.hh"
namespace moos {

/* requested msize; the server may lower it (QEMU local caps at 500K,
 * and warns "degraded performance" when the client asks for <= 8K) */
#define P9_MSIZE (512u * 1024u)
#define P9_CHUNK 2048
#define P9_ROOT_FID 0
#define P9_NOFID 0xffffffffu
#define P9_FIRST_FID 2
#define P9_LAST_FID 255

enum {
  P9_RLERROR = 7,
  P9_TLOPEN = 12,
  P9_RLOPEN = 13,
  P9_TLCREATE = 14,
  P9_RLCREATE = 15,
  P9_TGETATTR = 24,
  P9_RGETATTR = 25,
  P9_TREADDIR = 40,
  P9_RREADDIR = 41,
  P9_TMKDIR = 72,
  P9_RMKDIR = 73,
  P9_TVERSION = 100,
  P9_RVERSION = 101,
  P9_TATTACH = 104,
  P9_RATTACH = 105,
  P9_TWALK = 110,
  P9_RWALK = 111,
  P9_TREAD = 116,
  P9_RREAD = 117,
  P9_TWRITE = 118,
  P9_RWRITE = 119,
  P9_TCLUNK = 120,
  P9_RCLUNK = 121,
};

/* linux open flags used by 9P2000.L Tlopen */
#define P9_O_ACCMODE 0x00000003u

/* Tgetattr request bits (linux P9_STATS_*) */
#define P9_STATS_MODE 0x001u
#define P9_STATS_SIZE 0x200u

static struct hal::virtio::virtio_dev dev;
static struct hal::virtio::virtqueue vq;
static bool mounted;
static char mount_tag[32];

static uint8_t tbuf[P9_MSIZE] __attribute__((aligned(8)));
static uint8_t rbuf[P9_MSIZE] __attribute__((aligned(8)));

/* negotiated msize (Rversion): the bound for ALL later messages */
static uint32_t p9_msize = P9_MSIZE;

/* forward declaration for p9_ops */
extern const struct vfs_ops p9_ops;

/* ---- client lock: one rpc in flight at a time ---- */
static bool p9_locked;
static struct waitq p9_lock_wq;

/* pred: acquire the client lock (side effect!) — runs under sched_lock,
 * so the acquire and the sleep are one critical section */
static bool p9_acquire(void *ctx) {
  (void)ctx;
  if (p9_locked)
    return false;
  p9_locked = true;
  return true;
}

static void p9_lock(void) {
  if (!sched_started()) { /* boot ctx: single hart, no contention */
    p9_locked = true;
    return;
  }
  hal::hal_irq_disable();
  sched_wait_until(&p9_lock_wq, p9_acquire, nullptr);
  hal::hal_irq_enable();
}

static void p9_unlock(void) {
  if (!sched_started()) {
    p9_locked = false;
    return;
  }
  hal::hal_irq_disable();
  p9_locked = false;
  sched_wake_all(&p9_lock_wq);
  hal::hal_irq_enable();
}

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

/* ---- rpc: send tbuf, expect reply type == req + 1.
 * Returns 0, or a negative linux errno (server Rlerror / transport). */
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
  if (vq_xfer(&vq, tbuf, toff, rbuf, p9_msize, &rl))
    return MOOSK_EIO;

  uint32_t rsize = r32(0);
  uint8_t rtype = rbuf[4];
  if (rsize < 7 || rsize > p9_msize) {
    pr_err("9p: bad rsize %u (type %u)\n", rsize, rtype);
    return MOOSK_EIO;
  }
  if (rtype == P9_RLERROR) {
    int e = (int)r32(7);
    pr_dbg("9p: Rlerror %d for T%u\n", e, type);
    return e ? -e : MOOSK_EIO; /* server errno; 0 would read as success */
  }
  if (rtype != type + 1) {
    pr_err("9p: bad reply %u for T%u\n", rtype, type);
    return MOOSK_EIO;
  }
  pr_dbg("9p: T%u -> R%u size %u\n", type, rtype, rsize);
  return 0;
}

/* ---- fid table ---- */
static bool fid_used[P9_LAST_FID + 1];

static uint32_t fid_alloc(void) {
  for (uint32_t f = P9_FIRST_FID; f <= P9_LAST_FID; f++)
    if (!fid_used[f]) {
      fid_used[f] = true;
      return f;
    }
  return 0;
}

static void fid_free(uint32_t fid) {
  if (fid >= P9_FIRST_FID && fid <= P9_LAST_FID)
    fid_used[fid] = false;
}

/* walk root -> newfid along path ("" or "/" = root itself) */
static int p9_clunk(uint32_t fid);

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
      return MOOSK_ENAMETOOLONG;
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

/* lcreate: parent dir dfid, name; leaves newfid open for writing */
static int p9_lcreate(uint32_t dfid, const char *name) {
  toff = 7;
  w32(dfid);
  wstr(name);
  w32(0x1);   /* O_WRONLY: accmode only reaches the server */
  w32(0755u); /* mode */
  w32(0);     /* gid */
  return p9_rpc(P9_TLCREATE);
}

static int p9_read(uint32_t fid, uint64_t off, uint32_t count, uint32_t *out) {
  toff = 7;
  w32(fid);
  w64(off);
  w32(count);
  int rc = p9_rpc(P9_TREAD);
  if (rc)
    return rc;
  /* the server's count is untrusted: it must fit inside the reply
   * (rsize bounds rbuf) and the request, else the call-site memcpy reads
   * out of rbuf or overflows the caller's buffer */
  uint32_t rsize = r32(0), n = r32(7);
  if ((uint64_t)11 + n > rsize || n > count) {
    pr_err("9p: Rread count %u out of bounds (rsize %u, req %u)\n", n, rsize,
           count);
    return MOOSK_EIO;
  }
  *out = n;
  return 0;
}

/* Twrite: caller holds the lock; data copied into tbuf at offset 23 */
static int p9_write(uint32_t fid, uint64_t off, const void *buf,
                    uint32_t count) {
  if (23 + count > p9_msize)
    return MOOSK_E2BIG;
  toff = 7;
  w32(fid);
  w64(off);
  w32(count);
  volatile uint8_t *d = tcur();
  const uint8_t *s = (const uint8_t *)buf;
  for (uint32_t i = 0; i < count; i++)
    d[i] = s[i];
  toff += count;
  int rc = p9_rpc(P9_TWRITE);
  if (rc)
    return rc;
  return (int)r32(7); /* bytes written */
}

/* split path into parent ("" = root/cwd) + name at the last '/'.
 * Shared by p9_mkdir and the p9_open create path. dir must be a
 * VFS_PATH buffer; parent/name point into it. */
static int split_parent(const char *path, char *dir, const char **parent,
                        const char **name) {
  if (strlen(path) >= VFS_PATH)
    return MOOSK_ENAMETOOLONG;
  memcpy(dir, path, strlen(path) + 1);
  char *slash = NULL;
  for (char *p = dir; *p; p++)
    if (*p == '/')
      slash = p;
  if (!slash) { /* single component: parent is the root */
    *parent = "";
    *name = dir;
    return 0;
  }
  if (!slash[1])
    return MOOSK_EINVAL; /* trailing '/' */
  *slash = 0;
  *parent = dir;
  *name = slash + 1;
  return 0;
}

static int p9_mkdir(const char *path) {
  /* split into parent dir + name; walk parent, Tmkdir */
  char dir[VFS_PATH];
  const char *parent, *name;
  int rc = split_parent(path, dir, &parent, &name);
  if (rc)
    return rc;
  uint32_t dfid = fid_alloc();
  if (!dfid)
    return MOOSK_EMFILE;
  rc = p9_walk(parent, dfid);
  if (rc)
    goto out;

  toff = 7;
  w32(dfid);
  wstr(name);
  w32(0755u); /* mode */
  w32(0);     /* gid */
  rc = p9_rpc(P9_TMKDIR);
out:
  /* dfid was attached by the walk: clunk it server-side too, a mere
   * fid_free leaks the server-side fid and the next Twalk that
   * reuses the number fails with EINVAL */
  p9_clunk(dfid);
  fid_free(dfid);
  return rc;
}

/* stat via Tgetattr: size at rbuf+56, mode at rbuf+28 */
static int p9_getattr(uint32_t fid, uint32_t *mode, uint64_t *size) {
  toff = 7;
  w32(fid);
  w64(P9_STATS_MODE | P9_STATS_SIZE);
  int rc = p9_rpc(P9_TGETATTR);
  if (rc)
    return rc;
  *mode = r32(28);
  *size = r64(56);
  return 0;
}

/* Treaddir: Rreaddir = count[4] + records qid[13] cookie[8] type[1] name[s] */
static int p9_readdir(uint32_t fid, uint64_t off, uint32_t count,
                      uint32_t *out) {
  toff = 7;
  w32(fid);
  w64(off);
  w32(count);
  int rc = p9_rpc(P9_TREADDIR);
  if (rc)
    return rc;
  /* same untrusted-count rule as p9_read: the copy into the caller's
   * P9_CHUNK rdbuf must be bounded by rsize AND the requested count */
  uint32_t rsize = r32(0), n = r32(7);
  if ((uint64_t)11 + n > rsize || n > count) {
    pr_err("9p: Rreaddir count %u out of bounds (rsize %u, req %u)\n", n,
           rsize, count);
    return MOOSK_EIO;
  }
  *out = n;
  return 0;
}

static int p9_clunk(uint32_t fid) {
  toff = 7;
  w32(fid);
  return p9_rpc(P9_TCLUNK);
}

/* ---- per-open 9p file state (vfs priv) ---- */
struct p9file {
  uint32_t fid;
  uint64_t cookie; /* readdir position */
  uint32_t rdlen;  /* valid bytes in rdbuf (count first: counted_by refs it) */
  uint8_t *rdbuf; /* readdir batch cache */
  uint32_t rdpos;                         /* parse offset in rdbuf */
};

static int p9_open(const char *path, uint32_t flags, struct vfs_file *out) {
  uint32_t fid = fid_alloc();
  if (!fid)
    return MOOSK_EMFILE;

  struct p9file *f = (struct p9file *)calloc(1, sizeof(*f) + P9_CHUNK);
  if (!f) {
    fid_free(fid);
    return MOOSK_ENOMEM;
  }
  f->fid = fid;
  f->rdbuf = (uint8_t *)(f + 1);

  int rc;
  p9_lock(); /* the walk/lopen/create rpcs are one critical section:
              * unlocked, they race another task's rpc (e.g. the shell
              * clunking the ELF fd) and replies get cross-matched */
  if (flags & VFS_O_CREAT) {
    /* split parent/name, walk parent, create+open */
    char dir[VFS_PATH];
    const char *parent, *name;
    rc = split_parent(path, dir, &parent, &name);
    if (rc) {
      p9_unlock();
      fid_free(fid);
      mm_free(f);
      return rc;
    }
    uint32_t dfid = fid_alloc();
    if (!dfid) {
      rc = MOOSK_EMFILE;
    } else {
      rc = p9_walk(parent, dfid);
      if (!rc)
        rc = p9_lcreate(dfid, name);
      p9_clunk(dfid); /* attached by walk/lcreate: no server leak */
      fid_free(dfid);
    }
  } else {
    rc = p9_walk(path, fid);
    if (!rc)
      rc = p9_lopen(fid, flags & P9_O_ACCMODE);
  }
  p9_unlock();

  if (rc)
    goto err;
  out->ops = &p9_ops;
  out->priv = f;
  return 0;
err:
  /* the walk may have attached fid server-side (lopen failed after
   * it): clunk to avoid leaking the server-side fid */
  p9_lock();
  p9_clunk(fid);
  p9_unlock();
  fid_free(fid);
  mm_free(f);
  return rc;
}

static long p9_vfs_read(struct vfs_file *vf, void *buf, size_t len,
                        uint64_t off) {
  struct p9file *f = (struct p9file *)vf->priv;
  if (len > P9_CHUNK)
    len = P9_CHUNK;
  p9_lock();
  uint32_t n;
  int rc = p9_read(f->fid, off, (uint32_t)len, &n);
  p9_unlock();
  if (rc)
    return rc;
  memcpy(buf, rbuf + 11, n); /* count[4] then data */
  return n;
}

static long p9_vfs_write(struct vfs_file *vf, const void *buf, size_t len,
                         uint64_t off) {
  struct p9file *f = (struct p9file *)vf->priv;
  if (len > P9_CHUNK)
    len = P9_CHUNK;
  p9_lock();
  int rc = p9_write(f->fid, off, buf, (uint32_t)len);
  p9_unlock();
  return rc;
}

static int p9_vfs_readdir(struct vfs_file *vf, uint64_t *cookie, char *name,
                          size_t cap) {
  struct p9file *f = (struct p9file *)vf->priv;

  /* refill the per-file batch cache when exhausted */
  if (f->rdpos >= f->rdlen) {
    p9_lock();
    uint32_t n;
    int rc = p9_readdir(f->fid, f->cookie, P9_CHUNK, &n);
    if (!rc) {
      memcpy(f->rdbuf, rbuf + 11, n);
      f->rdlen = n;
      f->rdpos = 0;
    }
    p9_unlock();
    if (rc)
      return rc;
    if (!n)
      return 0; /* end */
  }
  /* one record: qid[13] cookie[8] type[1] name[s] */
  uint32_t i = f->rdpos;
  if (i + 24 > f->rdlen)
    return MOOSK_EIO;
  uint16_t nl = (uint16_t)(f->rdbuf[i + 22] | (f->rdbuf[i + 23] << 8));
  if (i + 24 + nl > f->rdlen)
    return MOOSK_EIO;
  /* advance by the ON-WIRE name length; clamp only what is copied, else
   * the next call parses mid-record */
  f->rdpos = i + 24 + nl;
  if (nl + 1 > cap)
    nl = (uint16_t)(cap - 1);
  memcpy(name, f->rdbuf + i + 24, nl);
  name[nl] = 0;
  f->cookie = 0;
  for (unsigned k = 0; k < 8; k++)
    f->cookie |= (uint64_t)f->rdbuf[i + 13 + k] << (8 * k);
  *cookie = f->cookie; /* mirrors the per-file iteration state */
  return 1;
}

static int p9_vfs_fstat(struct vfs_file *vf, struct vfs_stat *st) {
  struct p9file *f = (struct p9file *)vf->priv;
  p9_lock();
  int rc = p9_getattr(f->fid, &st->mode, &st->size);
  p9_unlock();
  return rc;
}

static int p9_vfs_close(struct vfs_file *vf) {
  struct p9file *f = (struct p9file *)vf->priv;
  p9_lock();
  int rc = p9_clunk(f->fid);
  p9_unlock();
  fid_free(f->fid);
  mm_free(f);
  return rc;
}

static int p9_vfs_mkdir(const char *path) {
  p9_lock();
  int rc = p9_mkdir(path);
  p9_unlock();
  return rc;
}

static int p9_vfs_stat(const char *path, struct vfs_stat *st) {
  uint32_t fid = fid_alloc();
  if (!fid)
    return MOOSK_EMFILE;
  p9_lock();
  int rc = p9_walk(path, fid);
  if (!rc)
    rc = p9_getattr(fid, &st->mode, &st->size);
  p9_clunk(fid);
  p9_unlock();
  fid_free(fid);
  return rc;
}

/* ---- mount ---- */
static struct hal::virtio::virtio_loc loc;

static int p9_mount(void) {
  if (mounted)
    return 0;
  if (hal::virtio::virtio_find(VIRTIO_DEVID_9P, &loc)) {
    pr_err("mount: no virtio-9p device\n");
    return MOOSK_ENODEV;
  }
  if (hal::virtio::virtio_dev_init(&dev, &loc, VIRTIO_F_VERSION_1 | VIRTIO_9P_F_MOUNT_TAG)) {
    pr_err("mount: device init failed\n");
    return MOOSK_ENODEV;
  }
  if (hal::virtio::virtio_irq_init(&dev, loc.irq)) {
    pr_err("mount: irq init failed\n");
    return MOOSK_ENODEV;
  }
  if (hal::virtio::virtio_queue_init(&dev, 0, &vq, 8)) {
    pr_err("mount: queue init failed\n");
    return MOOSK_ENODEV;
  }

  /* mount tag from config space: u16 length, then the bytes */
  uint8_t taglen[2];
  hal::virtio::virtio_config_read(&dev, 0, taglen, sizeof(taglen));
  uint32_t tl = (uint32_t)taglen[0] | ((uint32_t)taglen[1] << 8);
  if (tl > sizeof(mount_tag) - 1)
    tl = sizeof(mount_tag) - 1;
  char tag[64];
  hal::virtio::virtio_config_read(&dev, 2, tag, tl);
  for (uint32_t i = 0; i < tl; i++)
    mount_tag[i] = tag[i];
  mount_tag[tl] = 0;

  p9_lock();
  toff = 7;
  w32(P9_MSIZE);
  wstr("9P2000.L");
  int rc = p9_rpc(P9_TVERSION);
  if (!rc) {
    /* msize = min(ours, server's): every later message is so bound */
    uint32_t m = r32(7);
    if (m && m < p9_msize)
      p9_msize = m;
    toff = 7;
    w32(P9_ROOT_FID);
    w32(P9_NOFID);
    wstr("guest");
    wstr("");      /* aname: whole export */
    w32(P9_NOFID); /* n_uname */
    rc = p9_rpc(P9_TATTACH);
  }
  p9_unlock();
  if (rc)
    return rc;

  mounted = true;
  vfs_mount("/", &p9_ops);
  printk("mount: %s\n", mount_tag);
  return 0;
}

static int cmd_mount(struct console *con, int argc, const char *const *argv) {
  (void)argc;
  (void)argv;
  if (mounted) {
    sh_printf(con, "mount: already mounted as '%s'\n", mount_tag);
    return 0;
  }
  return p9_mount() != 0 ? -1 : 0; /* positive errnos are failures too */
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

/* ---- shell commands (generic VFS users) ---- */

/* resolve argv path against the calling task's cwd (syscall.c) */
int task_path(char *out, size_t cap, const char *name);

static int cmd_ls(struct console *con, int argc, const char *const *argv) {
  char path[VFS_PATH];
  if (argc < 2 || task_path(path, sizeof(path), argv[1]))
    memcpy(path, "/", 2);

  struct vfs_file f;
  int rc = vfs_open(path, VFS_O_RDONLY | VFS_O_DIRECTORY, &f);
  if (rc) {
    pr_err("ls: open '%s': %d\n", path, rc);
    return rc;
  }

  uint64_t cookie = 0;
  char name[256];
  for (;;) {
    rc = vfs_readdir(&f, &cookie, name, sizeof(name));
    if (rc <= 0)
      break;
    sh_printf(con, "%s\n", name);
  }
  vfs_close(&f);
  return rc < 0 ? rc : 0;
}
SHELL_CMD("ls", "list a directory", cmd_ls);

static int cmd_cat(struct console *con, int argc, const char *const *argv) {
  if (argc < 2) {
    pr_err("cat: need a path\n");
    return -1;
  }
  char path[VFS_PATH];
  int rc = task_path(path, sizeof(path), argv[1]);
  if (rc)
    return rc;

  struct vfs_file f;
  rc = vfs_open(path, VFS_O_RDONLY, &f);
  if (rc) {
    pr_err("cat: open '%s': %d\n", path, rc);
    return rc;
  }

  char buf[512];
  uint64_t off = 0;
  for (;;) {
    long n = vfs_read(&f, buf, sizeof(buf), off);
    if (n < 0) {
      pr_err("cat: read: %ld\n", n);
      rc = (int)n;
      break;
    }
    if (!n)
      break;
    con_tx_lock(con); /* whole chunk: a print region, see console.hh */
    for (long i = 0; i < n; i++)
      con_putc(con, buf[i]);
    con_tx_unlock(con);
    off += (uint64_t)n;
  }
  vfs_close(&f);
  return rc;
}

const struct vfs_ops p9_ops = {
    .name = "9p",
    .open = p9_open,
    .mkdir = p9_vfs_mkdir,
    .stat = p9_vfs_stat,
    .read = p9_vfs_read,
    .write = p9_vfs_write,
    .readdir = p9_vfs_readdir,
    .fstat = p9_vfs_fstat,
    .close = p9_vfs_close,
};

SHELL_CMD("cat", "print a file", cmd_cat);
} /* namespace moos */
