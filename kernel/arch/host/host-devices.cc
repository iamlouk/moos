/* host-devices.cc — the host runner's device models + emulated RAM:
 *   - RAM: one host mmap at HOSTBM_RAM_BASE, identity-mapped so
 *     guest physical == host address
 *   - host-console (PL011-like regs at HOSTBM_CONSOLE_BASE): tx -> stdout,
 *     rx fifo fed by the stdin thread (host-harts.cc)
 *   - hostfs (HOSTBM_HOSTFS_BASE): executes the posted hostfs_req with POSIX
 *     calls on the share dir
 *   - GIC-lite: GICD/GICR enable tracking only; the CPU interface is the
 *     emulated ICC_* sysregs (host-trap.cc)
 *   - PCIe ECAM: reads 0, writes dropped (no devices behind it here)
 * Device pages stay unmapped on the host, so guest accesses fault into
 * hostbm_mmio (host-trap.cc). */
#if defined(__APPLE__) && defined(__aarch64__)
#define _DARWIN_C_SOURCE 1 /* MAP_ANONYMOUS et al. under a POSIX default */
#endif

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

#include "host-harts.hh"
#include "hostfs-proto.hh"
#include "moosk/moosk.hh" /* MOOSK_E* (MOOSK_NATIVE build) */

uintptr_t hostbm_ram_base;
char hostbm_share[HOSTBM_SHARE_MAX];

struct hostbm_machine moos_host_bm_machine(void) {
  struct hostbm_machine m = {
      .ram_base = HOSTBM_RAM_BASE,
      .ram_size = HOSTBM_RAM_SIZE,
      .gicd_base = HOSTBM_GICD_BASE,
      .gicr_base = HOSTBM_GICR_BASE,
      .console_base = HOSTBM_CONSOLE_BASE,
      .hostfs_base = HOSTBM_HOSTFS_BASE,
      .virtio_base = HOSTBM_VIRTIO_BASE,
      .console_irq = HOSTBM_CONSOLE_IRQ,
      .virtio_irq = HOSTBM_VIRTIO_IRQ,
      .ram_link_base = HOSTBM_RAM_LINK_BASE,
  };
  return m;
}

uintptr_t moos_host_bm_map_ram(void) {
  void *p =
      mmap((void *)HOSTBM_RAM_BASE, HOSTBM_RAM_SIZE, PROT_READ | PROT_WRITE,
           MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  if (p == MAP_FAILED)
    return 0;
  hostbm_ram_base = (uintptr_t)p;
  return hostbm_ram_base;
}

/* ------------------------------------------------------------------ console */

enum : uintptr_t {
  CON_DR = 0x00,
  CON_FR = 0x18,
  CON_CR = 0x30,
  CON_IMSC = 0x38,
  CON_ICR = 0x44,
};
#define CON_FR_TXFF 0x20u
#define CON_FR_RXFE 0x10u
#define CON_IMSC_RXIM 0x10u
#define CON_RXFIFO 4096

static char con_rx[CON_RXFIFO];
static unsigned con_rx_head, con_rx_tail;
static unsigned con_imsc; /* the guest's interrupt mask, as PL011 IMSC */
static pthread_mutex_t con_mu = PTHREAD_MUTEX_INITIALIZER;
/* the stdin thread waits here while the fifo is full; the guest's DR reads
 * make room. Dropping instead loses input silently, so the fifo has no drop
 * path: a truncated command line is indistinguishable from a wrong one. */
static pthread_cond_t con_rx_cv = PTHREAD_COND_INITIALIZER;

static bool con_rx_empty_locked(void) { return con_rx_head == con_rx_tail; }

bool hostbm_console_rx_pending(void) {
  pthread_mutex_lock(&con_mu);
  bool pending = !con_rx_empty_locked();
  pthread_mutex_unlock(&con_mu);
  return pending;
}

void hostbm_console_rx_wake(void) {
  pthread_mutex_lock(&con_mu);
  pthread_cond_broadcast(&con_rx_cv);
  pthread_mutex_unlock(&con_mu);
}

/* raise the rx irq when the guest armed it and is idling: an rx irq landing
 * mid-boot livelocks the kernel, and the shell polls FR anyway */
static void con_rx_raise(void) {
  pthread_mutex_lock(&con_mu);
  bool pending = !con_rx_empty_locked() && (con_imsc & CON_IMSC_RXIM);
  pthread_mutex_unlock(&con_mu);
  if (pending && __atomic_load_n(&hostbm_guest_idled, __ATOMIC_ACQUIRE))
    moos_host_bm_raise_irq(0, HOSTBM_CONSOLE_IRQ);
}

/* called by the stdin reader thread: queue bytes (blocking while the fifo is
 * full — the guest, or a pipe of our own stdin, is the throttle) */
void hostbm_console_rx_push(const char *buf, size_t n) {
  pthread_mutex_lock(&con_mu);
  for (size_t i = 0; i < n; i++) {
    while ((con_rx_head + 1) % CON_RXFIFO == con_rx_tail) {
      if (__atomic_load_n(&hostbm_stop, __ATOMIC_ACQUIRE))
        goto out; /* powering off: input is moot */
      pthread_cond_wait(&con_rx_cv, &con_mu);
    }
    con_rx[con_rx_head] = buf[i];
    con_rx_head = (con_rx_head + 1) % CON_RXFIFO;
  }
out:
  pthread_mutex_unlock(&con_mu);
  con_rx_raise();
}

static bool console_read(uintptr_t off, unsigned width, uint64_t *val) {
  uint32_t v = 0;
  switch (off) {
  case CON_DR:
    pthread_mutex_lock(&con_mu);
    if (!con_rx_empty_locked()) {
      v = (unsigned char)con_rx[con_rx_tail];
      con_rx_tail = (con_rx_tail + 1) % CON_RXFIFO;
      pthread_cond_signal(&con_rx_cv); /* room: wake the stdin thread */
    }
    pthread_mutex_unlock(&con_mu);
    break;
  case CON_FR:
    pthread_mutex_lock(&con_mu);
    v = con_rx_empty_locked() ? CON_FR_RXFE : 0; /* tx never full here */
    pthread_mutex_unlock(&con_mu);
    break;
  case CON_IMSC:
    pthread_mutex_lock(&con_mu);
    v = con_imsc;
    pthread_mutex_unlock(&con_mu);
    break;
  case CON_CR:
  case CON_ICR:
    v = 0;
    break;
  default:
    return false;
  }
  *val = (width == 8) ? (v & 0xff) : v;
  return true;
}

static bool console_write(uintptr_t off, unsigned width, uint64_t val) {
  (void)width;
  switch (off) {
  case CON_DR: {
    char c = (char)(val & 0xff);
    ssize_t rc = write(1, &c, 1);
    (void)rc;
    return true;
  }
  case CON_IMSC:
    pthread_mutex_lock(&con_mu);
    con_imsc = (unsigned)val;
    pthread_mutex_unlock(&con_mu);
    /* level-triggered: unmasking with bytes waiting raises it again, which is
     * what resumes a driver that masked the source at a full rx ring */
    con_rx_raise();
    return true;
  case CON_CR:
  case CON_ICR:
    return true;
  default:
    return false;
  }
}

/* ------------------------------------------------------------------- gic */

#define GICD_CTLR 0x000UL
#define GICD_ISENABLER 0x100UL
#define GICR_WAKER 0x14UL
#define GICR_SGI_OFFSET 0x10000UL
#define GICR_ISENABLER0 0x100UL

/* the redistributor frame (low intids: SGIs + PPIs) owning absolute addr */
static struct hostbm_hart *gicr_frame(uintptr_t addr) {
  if (addr < HOSTBM_GICR_BASE)
    return NULL;
  unsigned hart = (unsigned)((addr - HOSTBM_GICR_BASE) / HOSTBM_GICR_STRIDE);
  return hart < hostbm_nharts ? &hostbm_harts[hart] : NULL;
}

static bool gicr_isenabler0(uintptr_t off) {
  return (off >= GICR_ISENABLER0 && off < GICR_ISENABLER0 + 4) ||
         (off >= GICR_SGI_OFFSET + GICR_ISENABLER0 &&
          off < GICR_SGI_OFFSET + GICR_ISENABLER0 + 4);
}

/* `reg` is GICD-relative; the redistributor frames follow it in the region */
static bool gic_read(uintptr_t reg, unsigned width, uint64_t *val) {
  (void)width;
  uintptr_t addr = HOSTBM_GICD_BASE + reg;
  if (addr >= HOSTBM_GICR_BASE) {
    struct hostbm_hart *h = gicr_frame(addr);
    *val =
        (h && gicr_isenabler0((addr - HOSTBM_GICR_BASE) % HOSTBM_GICR_STRIDE))
            ? h->irq_enabled & 0xffffffffu
            : 0; /* WAKER: ChildrenAsleep clear (awake); rest ignored */
    return true;
  }
  if (reg >= GICD_ISENABLER && reg < GICD_ISENABLER + 0x80)
    *val = (uint32_t)(hostbm_harts[0].irq_enabled >>
                      (32 * ((reg - GICD_ISENABLER) / 4)));
  else
    *val = 0; /* CTLR: RWP clear (distributor idle) */
  return true;
}

static bool gic_write(uintptr_t reg, unsigned width, uint64_t val) {
  (void)width;
  uintptr_t addr = HOSTBM_GICD_BASE + reg;
  if (addr >= HOSTBM_GICR_BASE) {
    struct hostbm_hart *h = gicr_frame(addr);
    /* RD_base ISENABLER0 and its SGI-frame copy enable the same low intids */
    if (h && gicr_isenabler0((addr - HOSTBM_GICR_BASE) % HOSTBM_GICR_STRIDE))
      h->irq_enabled |= (uint64_t)(uint32_t)val;
    return true; /* WAKER/IGROUPR0: no-op */
  }
  if (reg >= GICD_ISENABLER && reg < GICD_ISENABLER + 0x80) {
    /* SPI enable: routed to all harts (QEMU virt SPIs are not targeted) */
    uint64_t bits = (uint64_t)(uint32_t)val
                    << (32 * ((reg - GICD_ISENABLER) / 4));
    for (unsigned i = 0; i < hostbm_nharts; i++)
      hostbm_harts[i].irq_enabled |= bits;
  }
  return true; /* CTLR/IGROUPR: no-op */
}

/* ------------------------------------------------------------ virtio 9p */

static bool virtio_read_reg(uintptr_t off, unsigned width, uint64_t *val) {
  (void)width;
  return hostbm_virtio_active() && hostbm_virtio_read(off, val);
}

static bool virtio_write_reg(uintptr_t off, unsigned width, uint64_t val) {
  (void)width;
  return hostbm_virtio_active() && hostbm_virtio_write(off, val);
}

/* ------------------------------------------------------------------- ecam */

static bool ecam_read(uintptr_t off, unsigned width, uint64_t *val) {
  (void)off;
  (void)width;
  *val = 0; /* no devices behind PCIe ECAM in host mode */
  return true;
}

static bool ecam_write(uintptr_t off, unsigned width, uint64_t val) {
  (void)off;
  (void)width;
  (void)val;
  return true; /* dropped */
}

/* ------------------------------------------------------------------ hostfs */

static uint64_t g_hfs_status;
static uint64_t g_hfs_ret0, g_hfs_ret1;
static uint64_t g_hfs_req_addr;

/* host errno -> the moosk code the guest VFS speaks; anything unmapped is a
 * hard EIO, never a guess */
static int host_errno(void) {
  switch (errno) {
  case ENOENT:
    return MOOSK_ENOENT;
  case EACCES:
    return MOOSK_EACCES;
  case EPERM:
    return MOOSK_EPERM;
  case EISDIR:
    return MOOSK_EISDIR;
  case ENOTEMPTY:
    return MOOSK_ENOTEMPTY;
  case EEXIST:
    return MOOSK_EEXIST;
  case ENAMETOOLONG:
    return MOOSK_ENAMETOOLONG;
  case ENOSPC:
    return MOOSK_ENOSPC;
  case ENOMEM:
    return MOOSK_ENOMEM;
  case EINVAL:
    return MOOSK_EINVAL;
  case EBADF:
    return MOOSK_EBADF;
  case EROFS:
    return MOOSK_EROFS;
  case EMFILE:
    return MOOSK_EMFILE;
  default:
    return MOOSK_EIO;
  }
}

/* resolve a mount-relative guest path (no leading '/') under the share;
 * this is the one place a NUL is added (POSIX wants one) */
static const char *hfs_path(const char *rel, size_t rel_len, char *buf) {
  size_t root = strlen(hostbm_share);
  if (root + 1 + rel_len + 1 > HFS_PATH_MAX)
    return NULL;
  memcpy(buf, hostbm_share, root);
  buf[root] = '/';
  memcpy(buf + root + 1, rel, rel_len);
  buf[root + 1 + rel_len] = 0;
  return buf;
}

static void hfs_stat_result(struct hostfs_req *r, const struct stat *st) {
  r->ret0 = (uint64_t)st->st_size;
  r->ret1 = S_ISDIR(st->st_mode) ? HFS_VFS_S_IFDIR : HFS_VFS_S_IFREG;
}

static int hfs_open_flags(uint32_t f) {
  int oflags = ((f & 3) == HFS_VFS_O_RDWR)     ? O_RDWR
               : ((f & 3) == HFS_VFS_O_WRONLY) ? O_WRONLY
                                               : O_RDONLY;
  if (f & HFS_VFS_O_CREAT)
    oflags |= O_CREAT;
  if (f & HFS_VFS_O_DIRECTORY)
    oflags |= O_DIRECTORY;
  return oflags;
}

static char *hfs_path_arg(struct hostfs_req *r, char *buf) {
  const char *p = hfs_path((const char *)(uintptr_t)r->a0, (size_t)r->a1, buf);
  if (!p)
    r->ret0 = (uint64_t)(int64_t)MOOSK_ENAMETOOLONG;
  return (char *)p;
}

static void hfs_exec(struct hostfs_req *r) {
  char pbuf[HFS_PATH_MAX];
  char pbuf2[HFS_PATH_MAX];
  const char *p;
  r->ret0 = (uint64_t)(int64_t)MOOSK_EINVAL;
  r->ret1 = 0;
  switch (r->op) {
  case HFS_OP_STAT: {
    struct stat st;
    if (!(p = hfs_path_arg(r, pbuf)))
      return;
    if (stat(p, &st) != 0)
      r->ret0 = (uint64_t)(int64_t)host_errno();
    else
      hfs_stat_result(r, &st);
    return;
  }
  case HFS_OP_OPEN:
  case HFS_OP_CREATE: {
    if (!(p = hfs_path_arg(r, pbuf)))
      return;
    int fd = open(p, hfs_open_flags((uint32_t)r->a2), 0644);
    r->ret0 = fd < 0 ? (uint64_t)(int64_t)host_errno() : (uint64_t)(int64_t)fd;
    return;
  }
  case HFS_OP_MKDIR:
    if ((p = hfs_path_arg(r, pbuf)))
      r->ret0 = mkdir(p, 0755) ? (uint64_t)(int64_t)host_errno() : 0;
    return;
  case HFS_OP_UNLINK:
    if ((p = hfs_path_arg(r, pbuf)))
      r->ret0 = unlink(p) ? (uint64_t)(int64_t)host_errno() : 0;
    return;
  case HFS_OP_RMDIR:
    if ((p = hfs_path_arg(r, pbuf)))
      r->ret0 = rmdir(p) ? (uint64_t)(int64_t)host_errno() : 0;
    return;
  case HFS_OP_RENAME: {
    const char *oldp = hfs_path_arg(r, pbuf);
    const char *newp = oldp ? hfs_path_arg(r, pbuf2) : NULL;
    if (oldp && newp)
      r->ret0 = rename(oldp, newp) ? (uint64_t)(int64_t)host_errno() : 0;
    return;
  }
  case HFS_OP_READ:
  case HFS_OP_WRITE: {
    ssize_t n;
    if (r->op == HFS_OP_READ)
      n = pread((int)r->a0, (void *)(uintptr_t)r->a1, (size_t)r->a2,
                (off_t)r->a3);
    else
      n = pwrite((int)r->a0, (const void *)(uintptr_t)r->a1, (size_t)r->a2,
                 (off_t)r->a3);
    r->ret0 = n < 0 ? (uint64_t)(int64_t)host_errno() : (uint64_t)n;
    return;
  }
  case HFS_OP_CLOSE:
    r->ret0 = close((int)r->a0) ? (uint64_t)(int64_t)host_errno() : 0;
    return;
  case HFS_OP_TRUNCATE:
    r->ret0 = ftruncate((int)r->a0, (off_t)r->a1)
                  ? (uint64_t)(int64_t)host_errno()
                  : 0;
    return;
  case HFS_OP_FSTAT: {
    struct stat st;
    if (fstat((int)r->a0, &st) != 0)
      r->ret0 = (uint64_t)(int64_t)host_errno();
    else
      hfs_stat_result(r, &st);
    return;
  }
  case HFS_OP_DUP: {
    int fd = dup((int)r->a0);
    r->ret0 = fd < 0 ? (uint64_t)(int64_t)host_errno() : (uint64_t)(int64_t)fd;
    return;
  }
  case HFS_OP_READDIR: {
    /* a0=fd a1=cookie* a2=name buf a3=cap; the cookie is the 1-based entry
     * index. fdopendir owns its fd, so scan a dup (the guest's stays open);
     * the dup shares the directory offset, hence the rewind — without it
     * every readdir after the first resumed where the last one stopped. */
    int fd = dup((int)r->a0);
    if (fd < 0) {
      r->ret0 = (uint64_t)(int64_t)host_errno();
      return;
    }
    DIR *d = fdopendir(fd);
    if (!d) {
      int e = host_errno();
      close(fd);
      r->ret0 = (uint64_t)(int64_t)e;
      return;
    }
    rewinddir(d);
    uint64_t *cookie = (uint64_t *)(uintptr_t)r->a1;
    char *name = (char *)(uintptr_t)r->a2;
    uint64_t i = 0;
    long ret = 0;
    struct dirent *e;
    while ((e = readdir(d))) {
      if (i++ < *cookie)
        continue;
      size_t n = strlen(e->d_name);
      if (n > (size_t)r->a3)
        ret = MOOSK_ENAMETOOLONG;
      else {
        memcpy(name, e->d_name, n);
        ret = (long)n;
      }
      *cookie = i;
      break;
    }
    closedir(d);
    r->ret0 = (uint64_t)(int64_t)ret;
    return;
  }
  default:
    r->ret0 = (uint64_t)(int64_t)MOOSK_ENOSYS;
    return;
  }
}

static bool hostfs_read(uintptr_t off, unsigned width, uint64_t *val) {
  switch (off) {
  case HFS_RET0:
    *val = g_hfs_ret0;
    return true;
  case HFS_RET1:
    *val = g_hfs_ret1;
    return true;
  case HFS_STATUS:
    *val = (width == 8) ? (g_hfs_status & 0xff) : g_hfs_status;
    return true;
  default:
    return false;
  }
}

static bool hostfs_write(uintptr_t off, unsigned width, uint64_t val) {
  (void)width;
  switch (off) {
  case HFS_REQ:
    g_hfs_status = HFS_IDLE;
    g_hfs_req_addr = val;
    return true;
  case HFS_DOORBELL: {
    struct hostfs_req *r = (struct hostfs_req *)(uintptr_t)g_hfs_req_addr;
    hfs_exec(r);
    g_hfs_ret0 = r->ret0;
    g_hfs_ret1 = r->ret1;
    g_hfs_status = HFS_DONE;
    return true;
  }
  default:
    return false;
  }
}

/* ------------------------------------------------------------- dispatch */

/* every emulated device region, dispatched on the guest's faulting address */
struct mmio_dev {
  uintptr_t base;
  size_t size;
  bool (*read)(uintptr_t off, unsigned width, uint64_t *val);
  bool (*write)(uintptr_t off, unsigned width, uint64_t val);
};

static const struct mmio_dev DEVS[] = {
    {HOSTBM_CONSOLE_BASE, HOSTDEV_REG_SIZE, console_read, console_write},
    {HOSTBM_HOSTFS_BASE, HOSTDEV_REG_SIZE, hostfs_read, hostfs_write},
    {HOSTBM_GICD_BASE, HOSTBM_GICD_REGION_SIZE, gic_read, gic_write},
    {HOSTBM_VIRTIO_BASE, VIRTIO_MMIO_REG_SIZE, virtio_read_reg,
     virtio_write_reg},
    {HOSTBM_PCIE_ECAM_BASE, HOSTBM_PCIE_ECAM_SIZE, ecam_read, ecam_write},
};

bool hostbm_mmio(bool store, uintptr_t addr, unsigned width, uint64_t *val) {
  for (const struct mmio_dev &d : DEVS) {
    if (addr < d.base || addr - d.base >= d.size)
      continue;
    uintptr_t off = addr - d.base;
    return store ? d.write(off, width, *val) : d.read(off, width, val);
  }
  return false;
}
