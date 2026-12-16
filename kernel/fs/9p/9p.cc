/* 9P2000.L client over virtio-mmio, mounted via the kernel VFS.
 * Synchronous RPCs serialized by a sched-friendly lock; one fid per
 * open file (fid table), errors as negative linux errnos.
 * Message ids follow the final 9P2000.L spec (linux net/9p/protocol.h):
 * Tlopen=12, Tlcreate=14, Tgetattr=24, Tsetattr=26, Tmkdir=72, Treaddir=40,
 * plus the classic 9P2000 ids (Tversion=100, Tattach=104, Twalk=110,
 * Tread=116, Twrite=118, Tclunk=120). */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "config.hh"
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
#define P9_MSIZE cfg::fs_p9_msize
#define P9_CHUNK cfg::fs_p9_chunk
#define P9_ROOT_FID 0
#define P9_NOFID 0xffffffffu
#define P9_TWALK_MAX_NAMES                                                     \
  16 /* 9p protocol: one Twalk carries at most 16 names */
#define P9_FIRST_FID 2
#define P9_LAST_FID cfg::fs_p9_last_fid

enum {
  P9_RLERROR = 7,
  P9_TLOPEN = 12,
  P9_RLOPEN = 13,
  P9_TLCREATE = 14,
  P9_RLCREATE = 15,
  P9_TGETATTR = 24,
  P9_RGETATTR = 25,
  P9_TSETATTR = 26,
  P9_RSETATTR = 27,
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
  P9_TREMOVE = 122,
  P9_RREMOVE = 123,
};

/* linux open flags used by 9P2000.L Tlopen */
#define P9_O_ACCMODE 0x00000003u

/* Tgetattr request bits (linux P9_STATS_*) */
#define P9_STATS_MODE 0x001u
#define P9_STATS_SIZE 0x200u

/* Tsetattr valid bits (9P2000.L P9_ATTR_*): only size is ever set here */
#define P9_ATTR_SIZE (1u << 3)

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

/* client lock: one rpc in flight at a time (shared sleep_lock);
 * call sites take it as moosk::guard<sleep_lock>(&p9_lk)*/
static struct sleep_lock p9_lk("9p");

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

static void wstr(moosk::strref s) {
  uint16_t len = (uint16_t)s.size();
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

/* rpc: send tbuf, expect reply type == req + 1.
 * min_rsize: every field this call site reads must be inside the reply —
 * a short reply would otherwise read stale bytes from a previous response.
 * Returns 0, or a negative linux errno (server Rlerror / transport). */
static int p9_rpc(uint8_t type, uint32_t min_rsize) {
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
    if (rsize < 11) /* errno[4] at offset 7 */
      return MOOSK_EIO;
    int e = (int)r32(7);
    pr_dbg("9p: Rlerror %d for T%u\n", e, type);
    return e ? -e : MOOSK_EIO; /* server errno; 0 would read as success */
  }
  if (rtype != type + 1) {
    pr_err("9p: bad reply %u for T%u\n", rtype, type);
    return MOOSK_EIO;
  }
  if (rsize < min_rsize) {
    pr_err("9p: short R%u: rsize %u < %u\n", rtype, rsize, min_rsize);
    return MOOSK_EIO;
  }
  pr_dbg("9p: T%u -> R%u size %u\n", type, rtype, rsize);
  return 0;
}

/*
 * The table itself is guarded by p9_lk like everything else here: with
 * shell2 on SMP two tasks can drive fs commands concurrently, and an
 * unguarded alloc could hand the same fid to both (round-2 finding).
 * Call sites already holding p9_lk use the *_locked variants (the lock
 * is not recursive — a wrapper here would trip the tripwire); all
 * others go through the locking wrappers. */
static bool fid_used[P9_LAST_FID + 1];

static uint32_t fid_alloc_locked(void) MOOSK_REQUIRES(p9_lk) {
  for (uint32_t f = P9_FIRST_FID; f <= P9_LAST_FID; f++)
    if (!fid_used[f]) {
      fid_used[f] = true;
      return f;
    }
  return 0;
}

static void fid_free_locked(uint32_t fid) MOOSK_REQUIRES(p9_lk) {
  if (fid >= P9_FIRST_FID && fid <= P9_LAST_FID)
    fid_used[fid] = false;
}

static uint32_t fid_alloc(void) {
  moosk::guard<sleep_lock> g(&p9_lk);
  return fid_alloc_locked();
}

static void fid_free(uint32_t fid) {
  moosk::guard<sleep_lock> g(&p9_lk);
  fid_free_locked(fid);
}

/* walk root -> newfid along path ("" or "/" = root itself) */
static int p9_clunk(uint32_t fid);

/* walk start -> newfid along path ("" = start itself). A single Twalk
 * carries at most P9_TWALK_MAX_NAMES names, so a deeper path is walked in
 * chunks: each intermediate fid is clunked once the next chunk has been walked.
 * There is no component-count limit. */
static int p9_walk_from(uint32_t start, moosk::strref path, uint32_t newfid)
    MOOSK_REQUIRES(p9_lk) {
  moosk::strref comps[P9_TWALK_MAX_NAMES];
  uint32_t cur = start;
  uint32_t tmp = 0; /* intermediate fid still to be clunked */
  int rc = 0;

  for (;;) {
    unsigned n = 0;
    while (n < P9_TWALK_MAX_NAMES && !path.empty()) {
      while (!path.empty() && path[0] == '/')
        path = path.slice(1);
      if (path.empty())
        break;
      unsigned end = path.find('/');
      comps[n++] = path.slice(0, end);
      path = path.slice(end);
    }
    /* always send at least one Twalk: a zero-component walk is how a fid
     * gets attached to the root (the "" / "/" path case) */
    bool more = !path.empty();
    uint32_t to = newfid;
    if (more) {
      to = fid_alloc_locked(); /* p9_walk runs under p9_lk */
      if (!to) {
        rc = MOOSK_EMFILE;
        break;
      }
    }

    toff = 7;
    w32(cur);
    w32(to);
    w16((uint16_t)n);
    for (unsigned i = 0; i < n; i++)
      wstr(comps[i]);
    rc = p9_rpc(P9_TWALK, 9);

    if (tmp) { /* the fid we just walked from is no longer needed */
      p9_clunk(tmp);
      fid_free_locked(tmp);
      tmp = 0;
    }
    if (rc)
      break;
    cur = to;
    tmp = more ? to : 0;
    if (!more)
      break;
  }

  if (tmp) {
    p9_clunk(tmp);
    fid_free_locked(tmp);
  }
  return rc;
}

/* walk from the root (the old p9_walk) */
static int p9_walk(moosk::strref path, uint32_t newfid) MOOSK_REQUIRES(p9_lk) {
  return p9_walk_from(P9_ROOT_FID, path, newfid);
}

static int p9_lopen(uint32_t fid, uint32_t flags) {
  toff = 7;
  w32(fid);
  w32(flags);
  return p9_rpc(P9_TLOPEN, 24);
}

/* lcreate: dfid is the parent dir fid and becomes the new file's fid on
 * success (9P2000.L turns the fid into the open file), so the caller must
 * pass the fid it wants to keep using. accmode is the requested one. */
static int p9_lcreate(uint32_t dfid, moosk::strref name, uint32_t accmode) {
  toff = 7;
  w32(dfid);
  wstr(name);
  w32(accmode);
  w32(0755u); /* mode */
  w32(0);     /* gid */
  return p9_rpc(P9_TLCREATE, 24);
}

static int p9_read(uint32_t fid, uint64_t off, uint32_t count, uint32_t *out) {
  toff = 7;
  w32(fid);
  w64(off);
  w32(count);
  int rc = p9_rpc(P9_TREAD, 11);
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
  int rc = p9_rpc(P9_TWRITE, 11);
  if (rc)
    return rc;
  uint32_t w = r32(7); /* bytes written; untrusted: clamp to the request */
  return (int)(w > count ? count : w);
}

/* split path into parent ("" = root/cwd) + name at the last '/'.
 * Shared by p9_mkdir and the p9_open create path. Both results are
 * slices of path, so the caller must keep path alive for as long as it
 * uses them — no copy, no length cap. */
static int split_parent(moosk::strref path, moosk::strref *parent,
                        moosk::strref *name) {
  unsigned slash = path.size();
  for (unsigned i = path.size(); i > 0; i--)
    if (path[i - 1] == '/') {
      slash = i - 1;
      break;
    }
  if (slash == path.size()) { /* single component: parent is the root */
    *parent = moosk::strref();
    *name = path;
    return 0;
  }
  if (slash + 1 == path.size())
    return MOOSK_EINVAL; /* trailing '/' */
  *parent = path.slice(0, slash);
  *name = path.slice(slash + 1);
  return 0;
}

/* Tmkdir on an already-walked dir fid (the VFS resolved the parent to a
 * node); the dir node's fid is reused, not clunked */
static int p9_mkdir_on(uint32_t dfid, moosk::strref name)
    MOOSK_REQUIRES(p9_lk) {
  toff = 7;
  w32(dfid);
  wstr(name);
  w32(0755u); /* mode */
  w32(0);     /* gid */
  return p9_rpc(P9_TMKDIR, 7);
}

/* stat via Tgetattr: size at rbuf+56, mode at rbuf+28 */
static int p9_getattr(uint32_t fid, uint32_t *mode, uint64_t *size) {
  toff = 7;
  w32(fid);
  w64(P9_STATS_MODE | P9_STATS_SIZE);
  int rc = p9_rpc(P9_TGETATTR, 64);
  if (rc)
    return rc;
  *mode = r32(28);
  *size = r64(56);
  return 0;
}

/* Tsetattr with only the size bit: the server ftruncates (or truncates by
 * path when the fid has no open file handle). */
static int p9_setattr_size(uint32_t fid, uint64_t size) {
  toff = 7;
  w32(fid);
  w32(P9_ATTR_SIZE); /* valid */
  w32(0);            /* mode */
  w32(0);            /* uid */
  w32(0);            /* gid */
  w64(size);
  w64(0); /* atime_sec */
  w64(0); /* atime_nsec */
  w64(0); /* mtime_sec */
  w64(0); /* mtime_nsec */
  return p9_rpc(P9_TSETATTR, 7);
}

/* Treaddir: Rreaddir = count[4] + records qid[13] cookie[8] type[1] name[s] */
static int p9_readdir(uint32_t fid, uint64_t off, uint32_t count,
                      uint32_t *out) {
  toff = 7;
  w32(fid);
  w64(off);
  w32(count);
  int rc = p9_rpc(P9_TREADDIR, 11);
  if (rc)
    return rc;
  /* same untrusted-count rule as p9_read: the copy into the caller's
   * P9_CHUNK rdbuf must be bounded by rsize AND the requested count */
  uint32_t rsize = r32(0), n = r32(7);
  if ((uint64_t)11 + n > rsize || n > count) {
    pr_err("9p: Rreaddir count %u out of bounds (rsize %u, req %u)\n", n, rsize,
           count);
    return MOOSK_EIO;
  }
  *out = n;
  return 0;
}

static int p9_clunk(uint32_t fid) {
  toff = 7;
  w32(fid);
  return p9_rpc(P9_TCLUNK, 7);
}

/* Tremove: walk leaf from the dir fid, then remove it server-side */
static int p9_remove_from(uint32_t dfid, moosk::strref leaf)
    MOOSK_REQUIRES(p9_lk) {
  uint32_t fid = fid_alloc_locked(); /* the caller holds p9_lk */
  if (!fid)
    return MOOSK_EMFILE;
  int rc = p9_walk_from(dfid, leaf, fid);
  if (!rc) {
    toff = 7;
    w32(fid);
    rc = p9_rpc(P9_TREMOVE, 7);
  }
  p9_clunk(fid);
  fid_free_locked(fid);
  return rc;
}

struct p9file {
  uint32_t fid;
  uint64_t cookie; /* readdir position */
  uint32_t rdlen;  /* valid bytes in rdbuf (count first: counted_by refs it) */
  uint8_t *rdbuf;  /* readdir batch cache */
  uint32_t rdpos;  /* parse offset in rdbuf */
};

/* a looked-up node: a walked fid (the 9p node identity) */
struct p9node {
  uint32_t fid;
};

static struct p9file *p9file_new(uint32_t fid) {
  struct p9file *f = (struct p9file *)calloc(1, sizeof(*f) + P9_CHUNK);
  if (f) {
    f->fid = fid;
    f->rdbuf = (uint8_t *)(f + 1);
  }
  return f;
}

/* the mount point itself as a node: the root fid, walked into a fresh
 * (clunkable) fid */
static int p9_root(struct vfs_node *out) {
  uint32_t fid = fid_alloc();
  if (!fid)
    return MOOSK_EMFILE;
  int rc;
  {
    moosk::guard<sleep_lock> g(&p9_lk);
    rc = p9_walk_from(P9_ROOT_FID, moosk::strref(), fid);
    if (rc) {
      p9_clunk(fid);
      fid_free_locked(fid);
    }
  }
  if (rc)
    return rc;
  struct p9node *n = new p9node{fid};
  if (!n) {
    moosk::guard<sleep_lock> g(&p9_lk);
    p9_clunk(fid);
    fid_free_locked(fid);
    return MOOSK_ENOMEM;
  }
  out->ops = &p9_ops;
  out->priv = n;
  return 0;
}

/* resolve rel against the base node: walk from the base's fid */
static int p9_lookup_at(struct vfs_node *base, moosk::strref rel,
                        struct vfs_node *out) {
  struct p9node *b = (struct p9node *)base->priv;
  uint32_t fid = fid_alloc();
  if (!fid)
    return MOOSK_EMFILE;
  int rc;
  {
    moosk::guard<sleep_lock> g(&p9_lk);
    rc = p9_walk_from(b->fid, rel, fid);
    if (rc) {
      p9_clunk(fid);
      fid_free_locked(fid);
    }
  }
  if (rc)
    return rc;
  struct p9node *n = new p9node{fid};
  if (!n) {
    moosk::guard<sleep_lock> g(&p9_lk);
    p9_clunk(fid);
    fid_free_locked(fid);
    return MOOSK_ENOMEM;
  }
  out->ops = &p9_ops;
  out->priv = n;
  return 0;
}

/* open a resolved node: lopen the fid; on success the node (fid) moves
 * into the handle, on failure the caller releases the node */
static int p9_open_node(struct vfs_node *node, uint32_t flags,
                        struct vfs_file *out) {
  struct p9node *n = (struct p9node *)node->priv;
  struct p9file *f = p9file_new(n->fid);
  if (!f)
    return MOOSK_ENOMEM;
  int rc;
  {
    moosk::guard<sleep_lock> g(&p9_lk);
    rc = p9_lopen(f->fid, flags & P9_O_ACCMODE);
  }
  if (rc) {
    mm_free(f);
    return rc;
  }
  delete n; /* consumed: the fid now lives in the handle */
  out->ops = &p9_ops;
  out->priv = f;
  return 0;
}

static int p9_create(moosk::strref path, uint32_t flags, struct vfs_file *out) {
  uint32_t fid = fid_alloc();
  if (!fid)
    return MOOSK_EMFILE;
  struct p9file *f = p9file_new(fid);
  if (!f) {
    fid_free(fid);
    return MOOSK_ENOMEM;
  }

  int rc;
  bool split_failed = false;
  { /* the walk/create rpcs are one critical section: unlocked, they
     * race another task's rpc (e.g. the shell clunking the ELF fd) and
     * replies get cross-matched */
    moosk::guard<sleep_lock> g(&p9_lk);
    /* split parent/name, walk parent, create+open */
    moosk::strref parent, name;
    rc = split_parent(path, &parent, &name);
    if (rc) {
      split_failed = true; /* fid never attached server-side */
    } else {
      /* walk the PARENT into our own fid, then lcreate on it: 9P2000.L
       * turns that fid into the open file, so `fid` ends up being the
       * handle we hand out. (Creating on a throwaway fid and clunking
       * it left the returned handle unattached, so every write on a
       * freshly created file failed with EINVAL.) */
      rc = p9_walk(parent, fid);
      if (!rc)
        rc = p9_lcreate(fid, name, flags & P9_O_ACCMODE);
    }
  }

  if (split_failed) {
    fid_free(fid);
    mm_free(f);
    return rc;
  }
  if (rc)
    goto err;
  out->ops = &p9_ops;
  out->priv = f;
  return 0;
err:
  /* the walk may have attached fid server-side (lcreate failed after
   * it): clunk to avoid leaking the server-side fid */
  {
    moosk::guard<sleep_lock> g(&p9_lk);
    p9_clunk(fid);
    fid_free_locked(fid);
  }
  mm_free(f);
  return rc;
}

static long p9_vfs_read(struct vfs_file *vf, void *buf, size_t len,
                        uint64_t off) {
  struct p9file *f = (struct p9file *)vf->priv;
  if (len > P9_CHUNK)
    len = P9_CHUNK;
  uint32_t n;
  int rc;
  {
    moosk::guard<sleep_lock> g(&p9_lk);
    rc = p9_read(f->fid, off, (uint32_t)len, &n);
  }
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
  moosk::guard<sleep_lock> g(&p9_lk);
  return p9_write(f->fid, off, buf, (uint32_t)len);
}

static long p9_vfs_readdir(struct vfs_file *vf, uint64_t *cookie, char *name,
                           size_t cap) {
  struct p9file *f = (struct p9file *)vf->priv;
  if (!cap)
    return MOOSK_EINVAL;

  for (;;) {
    /* refill the per-file batch cache when exhausted */
    if (f->rdpos >= f->rdlen) {
      uint32_t n;
      int rc;
      {
        moosk::guard<sleep_lock> g(&p9_lk);
        rc = p9_readdir(f->fid, f->cookie, P9_CHUNK, &n);
        if (!rc) {
          memcpy(f->rdbuf, rbuf + 11, n);
          f->rdlen = n;
          f->rdpos = 0;
        }
      }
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
    /* the caller's buffer must hold the whole name: a truncated name would
     * be silently wrong, and the record is not consumed by an error */
    if (nl > cap)
      return MOOSK_ERANGE;
    /* advance by the ON-WIRE name length, never by what was copied, else the
     * next call parses mid-record */
    f->rdpos = i + 24 + nl;
    f->cookie = 0;
    for (unsigned k = 0; k < 8; k++)
      f->cookie |= (uint64_t)f->rdbuf[i + 13 + k] << (8 * k);
    /* skip the dot entries: 9p reports them, the other backends do not, and
     * the VFS readdir contract is a listing without them */
    if ((nl == 1 && f->rdbuf[i + 24] == '.') ||
        (nl == 2 && f->rdbuf[i + 24] == '.' && f->rdbuf[i + 25] == '.'))
      continue;
    memcpy(name, f->rdbuf + i + 24, nl);
    *cookie = f->cookie; /* mirrors the per-file iteration state */
    return (long)nl;
  }
}

static int p9_vfs_fstat(struct vfs_file *vf, struct vfs_stat *st) {
  struct p9file *f = (struct p9file *)vf->priv;
  moosk::guard<sleep_lock> g(&p9_lk);
  return p9_getattr(f->fid, &st->mode, &st->size);
}

static int p9_vfs_truncate(struct vfs_file *vf, uint64_t size) {
  struct p9file *f = (struct p9file *)vf->priv;
  moosk::guard<sleep_lock> g(&p9_lk);
  return p9_setattr_size(f->fid, size);
}

static int p9_vfs_close(struct vfs_file *vf) {
  struct p9file *f = (struct p9file *)vf->priv;
  int rc;
  {
    moosk::guard<sleep_lock> g(&p9_lk);
    rc = p9_clunk(f->fid);
    fid_free_locked(f->fid);
  }
  mm_free(f);
  return rc;
}

static int p9_vfs_mkdir_at(struct vfs_node *dir, moosk::strref leaf) {
  struct p9node *d = (struct p9node *)dir->priv;
  moosk::guard<sleep_lock> g(&p9_lk);
  return p9_mkdir_on(d->fid, leaf);
}

/* Tremove removes files and empty dirs alike (rmdir = unlink here) */
static int p9_vfs_unlink_at(struct vfs_node *dir, moosk::strref leaf) {
  struct p9node *d = (struct p9node *)dir->priv;
  moosk::guard<sleep_lock> g(&p9_lk);
  return p9_remove_from(d->fid, leaf);
}

static int p9_vfs_rmdir_at(struct vfs_node *dir, moosk::strref leaf) {
  return p9_vfs_unlink_at(dir, leaf);
}

static int p9_stat_node(struct vfs_node *node, struct vfs_stat *st) {
  struct p9node *n = (struct p9node *)node->priv;
  moosk::guard<sleep_lock> g(&p9_lk);
  return p9_getattr(n->fid, &st->mode, &st->size);
}

static int p9_release(struct vfs_node *node) {
  struct p9node *n = (struct p9node *)node->priv;
  {
    moosk::guard<sleep_lock> g(&p9_lk);
    p9_clunk(n->fid);
    fid_free_locked(n->fid);
  }
  delete n;
  return 0;
}

static struct hal::virtio::virtio_loc loc;

static int p9_mount(void) {
  if (mounted)
    return 0;
  if (hal::virtio::virtio_find(VIRTIO_DEVID_9P, &loc)) {
    pr_err("mount: no virtio-9p device\n");
    return MOOSK_ENODEV;
  }
  if (hal::virtio::virtio_dev_init(
          &dev, &loc, VIRTIO_F_VERSION_1 | VIRTIO_9P_F_MOUNT_TAG)) {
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

  int rc;
  {
    moosk::guard<sleep_lock> g(&p9_lk);
    toff = 7;
    w32(P9_MSIZE);
    wstr("9P2000.L");
    rc = p9_rpc(P9_TVERSION, 11);
    if (!rc) {
      /* msize = min(ours, server's): every later message is so bound */
      uint32_t m = r32(7);
      if (m && m < p9_msize)
        p9_msize = m;
      toff = 7;
      w32(P9_ROOT_FID);
      w32(P9_NOFID);
      wstr("guest");
      wstr(moosk::strref()); /* aname: whole export */
      w32(P9_NOFID);         /* n_uname */
      rc = p9_rpc(P9_TATTACH, 20);
    }
  }
  if (rc)
    return rc;

  mounted = true;
  vfs_mount("/", &p9_ops);
  printk("mount: %s\n", mount_tag);
  return 0;
}

SHELL_CMD("mount", "mount the virtio-9p share",
          [](struct console *con, int, const moosk::strref *) {
            if (mounted) {
              sh_printf(con, "mount: already mounted as '%s'\n", mount_tag);
              return 0;
            }
            return p9_mount() != 0 ? -1
                                   : 0; /* positive errnos are failures too */
          });

void fs9p_auto_mount(const struct dtb_node *root) {
  const struct dtb_node *chosen = dtb_get_child(root, "chosen");
  const struct dtb_prop *p =
      chosen ? dtb_get_prop(chosen, "moos,default-mount") : NULL;
  if (!p)
    return; /* boot dtb says nothing, mount manually */
  p9_mount();
}

const struct vfs_ops p9_ops = {
    .name = "9p",
    .root = p9_root,
    .lookup_at = p9_lookup_at,
    .open = p9_open_node,
    .create = p9_create,
    .mkdir_at = p9_vfs_mkdir_at,
    .unlink_at = p9_vfs_unlink_at,
    .rmdir_at = p9_vfs_rmdir_at,
    .rename_at = nullptr, /* 9P2000.L has no rename: vfs_rename falls back */
    .stat = p9_stat_node,
    .release = p9_release,
    .read = p9_vfs_read,
    .write = p9_vfs_write,
    .readdir = p9_vfs_readdir,
    .fstat = p9_vfs_fstat,
    .truncate = p9_vfs_truncate,
    .close = p9_vfs_close,
    .dup = nullptr, /* 9p files are not shareable across tasks */
    /* no poll ops: regular files are always ready (the vfs default) */
    .poll = nullptr,
    .poll_arm = nullptr,
    .poll_disarm = nullptr,
};
} /* namespace moos */
