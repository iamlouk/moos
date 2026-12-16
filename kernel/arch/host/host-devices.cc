/* host-devices.cc — the host runner's device models + emulated RAM:
 *   - RAM: one host mmap at HOSTBM_RAM_BASE (identity: guest physical ==
 *     host address, so the kernel's 1:1 map works unchanged)
 *   - host-console (PL011-like regs at HOSTBM_CONSOLE_BASE): tx -> stdout,
 *     rx fifo fed by the stdin reader thread (host-harts.cc), rx irq raised
 *     via hostbm_raise_irq
 *   - hostfs (HOSTBM_HOSTFS_BASE): the direct hosted vfs backend's device —
 *     executes the posted hostfs_req with POSIX calls on the share dir
 *   - GIC-lite: GICD/GICR MMIO (enable tracking; WAKER/RWP read as done) —
 *     the CPU interface itself is the emulated ICC_* sysregs (host-trap.cc)
 * Device pages stay unmapped on the host, so guest accesses fault into
 * hostbm_mmio_read/write (host-trap.cc). */
#if defined(__APPLE__) && defined(__aarch64__)
#define _XOPEN_SOURCE 700
#endif
#ifndef MAP_ANON
#define MAP_ANON 0x1000 /* macOS */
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
size_t hostbm_ram_size = HOSTBM_RAM_SIZE;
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
      .ram_link_base = 0x40000000UL, /* QEMU virt RAM base (linker.ld) */
  };
  return m;
}

uintptr_t moos_host_bm_map_ram(void) {
  void *p =
      mmap((void *)HOSTBM_RAM_BASE, HOSTBM_RAM_SIZE, PROT_READ | PROT_WRITE,
           MAP_FIXED | MAP_PRIVATE | MAP_ANON, -1, 0);
  if (p == MAP_FAILED)
    return 0;
  hostbm_ram_base = (uintptr_t)p;
  return hostbm_ram_base;
}

enum {
  CON_DR = 0x00,
  CON_FR = 0x18,
  CON_CR = 0x30,
  CON_IMSC = 0x38,
  CON_ICR = 0x44,
};
#define CON_FR_TXFF 0x20u
#define CON_FR_RXFE 0x10u

#define CON_RXFIFO 4096
#define CON_IMSC_RXIM 0x10u
static char con_rx[CON_RXFIFO];
static unsigned con_rx_head, con_rx_tail;
static unsigned con_imsc; /* the guest's interrupt mask, as PL011 IMSC */
static pthread_mutex_t con_mu = PTHREAD_MUTEX_INITIALIZER;
/* the stdin thread waits here while the fifo is full; the guest's DR reads
 * make room. Dropping instead loses input silently: a truncated command line
 * is indistinguishable from a wrong one, so the fifo has no drop path. */
static pthread_cond_t con_rx_cv = PTHREAD_COND_INITIALIZER;

/* poweroff: release a stdin thread that is waiting for fifo room */
void hostbm_console_rx_wake(void) {
  pthread_mutex_lock(&con_mu);
  pthread_cond_broadcast(&con_rx_cv);
  pthread_mutex_unlock(&con_mu);
}

/* true if the console rx fifo has unread bytes */
int hostbm_console_rx_pending(void) {
  pthread_mutex_lock(&con_mu);
  int p = con_rx_head != con_rx_tail;
  pthread_mutex_unlock(&con_mu);
  return p;
}

/* called by the stdin reader thread: queue bytes, then raise the console
 * irq on hart 0 (the boot hart services external I/O). Blocks while the fifo
 * is full — the guest (or this process's own stdin pipe) is the throttle. */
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
out:;
  int rx_pending = con_rx_head != con_rx_tail && (con_imsc & CON_IMSC_RXIM);
  pthread_mutex_unlock(&con_mu);
  /* Raise the rx IRQ only once the guest has armed the console interrupt
   * AND idled (wfi): an rx IRQ landing mid-boot livelocks the kernel. The
   * shell polls FR, so input is consumed even without the IRQ. */
  if (n && rx_pending && __atomic_load_n(&hostbm_guest_idled, __ATOMIC_ACQUIRE))
    moos_host_bm_raise_irq(0, HOSTBM_CONSOLE_IRQ);
}

static bool console_read(uintptr_t off, unsigned width, uint64_t *val) {
  uint32_t v = 0;
  switch (off) {
  case CON_DR: {
    pthread_mutex_lock(&con_mu);
    if (con_rx_head != con_rx_tail) {
      v = (unsigned char)con_rx[con_rx_tail];
      con_rx_tail = (con_rx_tail + 1) % CON_RXFIFO;
      pthread_cond_signal(&con_rx_cv); /* room: wake the stdin thread */
    }
    pthread_mutex_unlock(&con_mu);
    break;
  }
  case CON_FR:
    pthread_mutex_lock(&con_mu);
    v = (con_rx_head == con_rx_tail) ? CON_FR_RXFE : 0;
    pthread_mutex_unlock(&con_mu);
    break; /* tx fifo never full: the host drains instantly */
  case CON_CR:
  case CON_ICR:
    v = 0;
    break;
  case CON_IMSC:
    v = con_imsc;
    break;
  default:
    return false;
  }
  *val = (width == 8) ? (v & 0xff) : v;
  return true;
}

static bool console_write(uintptr_t off, unsigned width, uint64_t val) {
  switch (off) {
  case CON_DR: {
    char c = (char)(val & 0xff);
    ssize_t rc = write(1, &c, 1);
    (void)rc;
    return true;
  }
  case CON_IMSC: {
    pthread_mutex_lock(&con_mu);
    con_imsc = (unsigned)val;
    /* level-triggered rx: unmasking with bytes waiting raises it again, which
     * is what resumes a driver that masked the source at a full rx ring */
    int rx_pending = con_rx_head != con_rx_tail && (con_imsc & CON_IMSC_RXIM);
    pthread_mutex_unlock(&con_mu);
    if (rx_pending && __atomic_load_n(&hostbm_guest_idled, __ATOMIC_ACQUIRE))
      moos_host_bm_raise_irq(0, HOSTBM_CONSOLE_IRQ);
    return true;
  }
  case CON_ICR:
  case CON_CR:
    return true;
  default:
    return false;
  }
}

#define GICD_CTLR 0x000
#define GICD_IGROUPR 0x080
#define GICD_ISENABLER 0x100
#define GICR_STRIDE 0x20000UL
#define GICR_WAKER 0x14
#define GICR_SGI_OFFSET 0x10000
#define GICR_IGROUPR0 0x80
#define GICR_ISENABLER0 0x100

static bool gic_read(struct hostbm_hart *h, uintptr_t addr, unsigned width,
                     uint64_t *val) {
  uint32_t v = 0;
  if (addr >= HOSTBM_GICR_BASE) {
    unsigned hart = (unsigned)((addr - HOSTBM_GICR_BASE) / GICR_STRIDE);
    uintptr_t off = (addr - HOSTBM_GICR_BASE) % GICR_STRIDE;
    if (off == GICR_WAKER)
      v = 0; /* ChildrenAsleep clear: redistributor awake */
    else if ((off >= GICR_ISENABLER0 && off < GICR_ISENABLER0 + 4) ||
             (off >= GICR_SGI_OFFSET + GICR_ISENABLER0 &&
              off < GICR_SGI_OFFSET + GICR_ISENABLER0 + 4)) {
      /* RD_base ISENABLER0 (SGIs 0-15 + PPIs 16-31) and SGI-frame copy */
      if (hart < hostbm_nharts)
        v = (uint32_t)(hostbm_harts[hart].irq_enabled & 0xffffffffu);
    }
  } else {
    uintptr_t off = addr - HOSTBM_GICD_BASE;
    if (off == GICD_CTLR)
      v = 0; /* RWP clear: distributor idle */
    else if (off >= GICD_ISENABLER && off < GICD_ISENABLER + 0x80)
      v = (uint32_t)(hostbm_harts[0].irq_enabled >>
                     (32 * ((off - GICD_ISENABLER) / 4)));
  }
  *val = v;
  (void)h;
  (void)width;
  return true;
}

static bool gic_write(struct hostbm_hart *h, uintptr_t addr, unsigned width,
                      uint64_t val) {
  (void)width;
  if (addr >= HOSTBM_GICR_BASE) {
    unsigned hart = (unsigned)((addr - HOSTBM_GICR_BASE) / GICR_STRIDE);
    uintptr_t off = (addr - HOSTBM_GICR_BASE) % GICR_STRIDE;
    if ((off >= GICR_ISENABLER0 && off < GICR_ISENABLER0 + 4) ||
        (off >= GICR_SGI_OFFSET + GICR_ISENABLER0 &&
         off < GICR_SGI_OFFSET + GICR_ISENABLER0 + 4)) {
      /* RD_base ISENABLER0 (SGI/PPI) and SGI-frame copy: both enable the
       * same per-hart low intids */
      if (hart < hostbm_nharts)
        hostbm_harts[hart].irq_enabled |= (uint64_t)(uint32_t)val;
      return true;
    }
    return true; /* WAKER/IGROUPR0: no-op */
  }
  uintptr_t off = addr - HOSTBM_GICD_BASE;
  if (off >= GICD_ISENABLER && off < GICD_ISENABLER + 0x80) {
    /* SPI enable: route to all harts (QEMU virt SPIs are not targeted) */
    unsigned word = (unsigned)((off - GICD_ISENABLER) / 4);
    uint64_t bits = (uint64_t)(uint32_t)val << (32 * word);
    for (unsigned i = 0; i < hostbm_nharts; i++)
      hostbm_harts[i].irq_enabled |= bits;
    return true;
  }
  return true; /* CTLR/IGROUPR: no-op */
}

static uint64_t g_hfs_status;
static uint64_t g_hfs_ret0, g_hfs_ret1;
static uint64_t g_hfs_req_addr;

static int host_errno(void) {
  switch (errno) {
  case ENOENT:
    return MOOSK_ENOENT;
  case EACCES:
    return MOOSK_EACCES;
  case EISDIR:
    return MOOSK_EISDIR;
  case ENOTEMPTY:
    return MOOSK_ENOTEMPTY;
  case ENOSPC:
    return MOOSK_ENOSPC;
  case ENOMEM:
    return MOOSK_ENOMEM;
  case EINVAL:
    return MOOSK_EINVAL;
  case EBADF:
    return MOOSK_EBADF;
  default:
    return MOOSK_EIO;
  }
}

/* resolve a mount-relative guest path (no leading '/') under the share;
 * writes a NUL-terminated host path into buf (the one place a NUL is
 * added — POSIX wants it) */
static const char *hfs_path(const char *rel, size_t rel_len, char *buf,
                            size_t cap) {
  size_t root = strlen(hostbm_share);
  if (root + 1 + rel_len + 1 > cap)
    return NULL;
  memcpy(buf, hostbm_share, root);
  buf[root] = '/';
  memcpy(buf + root + 1, rel, rel_len);
  buf[root + 1 + rel_len] = 0;
  return buf;
}

static void hfs_exec(struct hostfs_req *r) {
  char pbuf[4096];
  char pbuf2[4096];
  const char *p;
  r->ret0 = (uint64_t)(int64_t)MOOSK_EINVAL;
  r->ret1 = 0;
  if (r->op == HFS_OP_RENAME) {
    const char *oldp = hfs_path((const char *)(uintptr_t)r->a0, (size_t)r->a1,
                                pbuf, sizeof(pbuf));
    const char *newp = hfs_path((const char *)(uintptr_t)r->a2, (size_t)r->a3,
                                pbuf2, sizeof(pbuf2));
    if (!oldp || !newp) {
      r->ret0 = (uint64_t)(int64_t)MOOSK_ENAMETOOLONG;
      return;
    }
    r->ret0 = rename(oldp, newp) ? (uint64_t)(int64_t)host_errno() : 0;
    return;
  }
  switch (r->op) {
  case HFS_OP_STAT:
  case HFS_OP_OPEN:
  case HFS_OP_CREATE:
  case HFS_OP_MKDIR:
  case HFS_OP_UNLINK:
  case HFS_OP_RMDIR:
  case HFS_OP_RENAME: {
    p = hfs_path((const char *)(uintptr_t)r->a0, (size_t)r->a1, pbuf,
                 sizeof(pbuf));
    if (!p) {
      r->ret0 = (uint64_t)(int64_t)MOOSK_ENAMETOOLONG;
      break;
    }
    if (r->op == HFS_OP_STAT) {
      struct stat st;
      if (stat(p, &st) != 0) {
        r->ret0 = (uint64_t)(int64_t)host_errno();
        break;
      }
      r->ret0 = (uint64_t)st.st_size;
      r->ret1 = S_ISDIR(st.st_mode) ? HFS_VFS_S_IFDIR : HFS_VFS_S_IFREG;
    } else if (r->op == HFS_OP_OPEN || r->op == HFS_OP_CREATE) {
      int oflags = O_RDONLY;
      uint32_t f = (uint32_t)r->a2;
      if ((f & 3) == HFS_VFS_O_RDWR)
        oflags = O_RDWR;
      else if ((f & 3) == HFS_VFS_O_WRONLY)
        oflags = O_WRONLY;
      if (f & HFS_VFS_O_CREAT)
        oflags |= O_CREAT;
      if (f & HFS_VFS_O_DIRECTORY)
        oflags |= O_DIRECTORY;
      int fd = open(p, oflags, 0644);
      if (fd < 0) {
        r->ret0 = (uint64_t)(int64_t)host_errno();
        break;
      }
      r->ret0 = (uint64_t)(int64_t)fd;
    } else if (r->op == HFS_OP_MKDIR) {
      r->ret0 = mkdir(p, 0755) ? (uint64_t)(int64_t)host_errno() : 0;
    } else if (r->op == HFS_OP_UNLINK) {
      r->ret0 = unlink(p) ? (uint64_t)(int64_t)host_errno() : 0;
    } else {
      r->ret0 = rmdir(p) ? (uint64_t)(int64_t)host_errno() : 0;
    }
    break;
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
    break;
  }
  case HFS_OP_CLOSE: {
    r->ret0 = close((int)r->a0) ? (uint64_t)(int64_t)host_errno() : 0;
    break;
  }
  case HFS_OP_TRUNCATE: {
    r->ret0 = ftruncate((int)r->a0, (off_t)r->a1)
                  ? (uint64_t)(int64_t)host_errno()
                  : 0;
    break;
  }
  case HFS_OP_FSTAT: {
    struct stat st;
    if (fstat((int)r->a0, &st) != 0) {
      r->ret0 = (uint64_t)(int64_t)host_errno();
      break;
    }
    r->ret0 = (uint64_t)st.st_size;
    r->ret1 = S_ISDIR(st.st_mode) ? HFS_VFS_S_IFDIR : HFS_VFS_S_IFREG;
    break;
  }
  case HFS_OP_DUP: {
    int fd = dup((int)r->a0);
    r->ret0 = fd < 0 ? (uint64_t)(int64_t)host_errno() : (uint64_t)(int64_t)fd;
    break;
  }
  case HFS_OP_READDIR: {
    /* a0=fd a1=cookie* a2=name buf a3=cap; cookie is the 1-based entry index.
     * fdopendir takes ownership of the fd, so operate on a dup and let
     * closedir close only the dup — the guest's fd stays open. The dup shares
     * the guest fd's directory offset, so rewind: the cookie is the position,
     * and without this every readdir after the first started where the last
     * one stopped and the listing silently ended at ".". */
    int fd = dup((int)r->a0);
    if (fd < 0) {
      r->ret0 = (uint64_t)(int64_t)host_errno();
      break;
    }
    DIR *d = fdopendir(fd);
    if (!d) {
      int e = host_errno();
      close(fd);
      r->ret0 = (uint64_t)(int64_t)e;
      break;
    }
    rewinddir(d);
    uint64_t *cookie = (uint64_t *)(uintptr_t)r->a1;
    char *name = (char *)(uintptr_t)r->a2;
    uint64_t i = 0;
    struct dirent *e;
    long ret = 0;
    while ((e = readdir(d))) {
      if (i++ < *cookie)
        continue;
      size_t n = strlen(e->d_name);
      if (n > (size_t)r->a3) {
        ret = MOOSK_ENAMETOOLONG;
      } else {
        memcpy(name, e->d_name, n);
        ret = (long)n;
      }
      *cookie = i;
      break;
    }
    closedir(d);
    r->ret0 = (uint64_t)(int64_t)ret;
    break;
  }
  default:
    r->ret0 = (uint64_t)(int64_t)MOOSK_ENOSYS;
    break;
  }
}

static bool hostfs_read(uintptr_t off, unsigned width, uint64_t *val) {
  uint32_t v = 0;
  switch (off) {
  case HFS_STATUS:
    v = (uint32_t)g_hfs_status;
    break;
  case HFS_RET0:
    *val = g_hfs_ret0;
    return true;
  case HFS_RET1:
    *val = g_hfs_ret1;
    return true;
  default:
    return false;
  }
  *val = (width == 8) ? (v & 0xff) : v;
  return true;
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

bool hostbm_mmio_read(uintptr_t addr, unsigned width, uint64_t *val) {
  if (addr >= 0x4000000000ull && addr < 0x4100000000ull) {
    *val = 0; /* PCIe ECAM: no devices behind it in host mode */
    return true;
  }
  if (addr >= HOSTBM_CONSOLE_BASE && addr < HOSTBM_CONSOLE_BASE + 0x1000)
    return console_read(addr - HOSTBM_CONSOLE_BASE, width, val);
  if (addr >= HOSTBM_HOSTFS_BASE && addr < HOSTBM_HOSTFS_BASE + 0x1000)
    return hostfs_read(addr - HOSTBM_HOSTFS_BASE, width, val);
  if (addr >= HOSTBM_GICD_BASE && addr < HOSTBM_GICR_BASE + 0x100000)
    return gic_read(hostbm_hart_self(), addr, width, val);
  if (addr >= HOSTBM_VIRTIO_BASE && addr < HOSTBM_VIRTIO_BASE + 0x200)
    return hostbm_virtio_active() &&
           hostbm_virtio_read(addr - HOSTBM_VIRTIO_BASE, width, val);
  return false;
}

bool hostbm_mmio_write(uintptr_t addr, unsigned width, uint64_t val) {
  if (addr >= 0x4000000000ull && addr < 0x4100000000ull)
    return true; /* PCIe ECAM: no devices, writes dropped */
  if (addr >= HOSTBM_CONSOLE_BASE && addr < HOSTBM_CONSOLE_BASE + 0x1000)
    return console_write(addr - HOSTBM_CONSOLE_BASE, width, val);
  if (addr >= HOSTBM_HOSTFS_BASE && addr < HOSTBM_HOSTFS_BASE + 0x1000)
    return hostfs_write(addr - HOSTBM_HOSTFS_BASE, width, val);
  if (addr >= HOSTBM_GICD_BASE && addr < HOSTBM_GICR_BASE + 0x100000)
    return gic_write(hostbm_hart_self(), addr, width, val);
  if (addr >= HOSTBM_VIRTIO_BASE && addr < HOSTBM_VIRTIO_BASE + 0x200)
    return hostbm_virtio_active() &&
           hostbm_virtio_write(addr - HOSTBM_VIRTIO_BASE, width, val);
  return false;
}
