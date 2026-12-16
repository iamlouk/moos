/* kernel/wasm.cc — run-wasm: load a wasm module from the VFS and run it in
 * KERNEL space through the Rust wasm engine (wasm/ crate, nostd staticlib
 * libmoos_wasm.a; C API in the cbindgen-generated wasm.h). The module is
 * fully validated before instantiation and every guest memory access is
 * bounds-checked at runtime; traps kill the guest, not the kernel.
 */
#include "wasm.h"

#include "config.hh"
#include "console.hh"
#include "drivers/virtio/vrng.hh"
#include "fb.hh"
#include "hal.hh"
#include "mm.hh"
#include "moosk/alloc.hh"
#include "moosk/string.hh"
#include "net.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "syscall.hh"
#include "time.hh"
#include "vfs.hh"

/* extern "C" shims the Rust staticlib calls for allocation + panics (used
 * before the ctx ops are installed and by the panic handler) */
extern "C" {
void *moos_wasm_kmalloc(size_t size, size_t align) {
  return moosk_alloc_aligned(size, align);
}
void moos_wasm_kfree(void *p) { free(p); }
void moos_wasm_kpanic(const uint8_t *msg, uintptr_t len) {
  moos::panic("moos-wasm: %v", moosk::strarg{(const char *)msg, (unsigned)len});
}
}

namespace moos {
namespace {

/* the engine's last error as a (ptr, len) view — no NUL anywhere */
static moosk::strref wasm_err(MoosWASMCtx *ctx) {
  uintptr_t len = 0;
  const uint8_t *p = moos_wasm_ctx_last_error(ctx, &len);
  return moosk::strref{(const char *)p, (unsigned)len};
}

void *k_alloc(size_t size, size_t align) {
  return moosk_alloc_aligned(size, align);
}
void k_dealloc(void *p, size_t, size_t) { free(p); }

/* JIT code memory (W^X): contiguous pages, written RW, flipped R|X on
 * seal, flipped back and freed on code_free. */
uint8_t *k_code_alloc(size_t size) {
  size_t npages = (size + hal::page_size - 1) >> hal::page_shift;
  if (!npages)
    npages = 1;
  return (uint8_t *)mm_pages_alloc_contig(npages);
}
void k_code_protect(uint8_t *base, size_t size) {
#if defined(__x86_64__)
  /* the x86_64 kernel 1:1 leaves are RWX; there is no per-page kprotect */
  (void)base;
  (void)size;
#else
  size_t len = (size + hal::page_mask) & ~hal::page_mask;
  if (hal::mmu_kprotect((uintptr_t)base, len, MMU_PROT_R | MMU_PROT_X))
    return;
#if defined(__riscv)
  __asm__ volatile("fence.i" ::: "memory");
#elif defined(__aarch64__)
  __asm__ volatile("ic iallu\ndsb ish\nisb" ::: "memory");
#endif
#endif
}
void k_code_free(uint8_t *base, size_t size) {
  size_t len = (size + hal::page_mask) & ~hal::page_mask;
#if !defined(__x86_64__)
  hal::mmu_kprotect((uintptr_t)base, len, MMU_PROT_R | MMU_PROT_W);
#endif
  for (size_t off = 0; off < len; off += hal::page_size)
    mm_page_free(base + off);
}

/* WASI argv for the module being run: argv[0] = the module path, then any
 * extra run-wasm arguments. Static because the ops table is filled once;
 * set by cmd_run_wasm before instantiate. The BKL is RELEASED while the
 * guest runs (bkl_guest_begin/end), so two shells (boot console +
 * virtio-serial) can invoke run-wasm concurrently — the args are guarded
 * by this lock, held from before the args are set until the invoke ends.
 * The preview2 file-fd table below is guarded by the same lock. */
/* wasm argv/fd limits: the dhall limits.wasm knobs (canonical in
 * configs/schema.dhall, exposed as cfg::wasm_* in config.hh) */
#define WASM_MAX_ARGS cfg::wasm_max_args
#define WASM_MAX_ARG_LEN cfg::wasm_max_arg_len
#define WASM_MAX_FILE_FDS cfg::wasm_max_file_fds
static moos::sleep_lock g_wasm_args_lock("run-wasm args");
static char g_wasm_args[WASM_MAX_ARGS][WASM_MAX_ARG_LEN] MOOSK_GUARDED_BY(
    g_wasm_args_lock);
/* the guest ABI is (ptr, len), so the stored args are not NUL-terminated */
static uint32_t g_wasm_arglen[WASM_MAX_ARGS] MOOSK_GUARDED_BY(g_wasm_args_lock);
static uint32_t g_wasm_nargs MOOSK_GUARDED_BY(g_wasm_args_lock);

/* WASI preview2 fds: 0-2 = console stdio, 3 = preopen dir (the VFS root "/"),
 * 4.. = files/dirs opened via path-open. A directory opened with
 * OFLAG_DIRECTORY is itself usable as a dirfd in the path-* ops (multiple
 * preopens); its absolute path is kept in the slot. The table is
 * per-invocation: cmd_run_wasm holds g_wasm_args_lock across the whole
 * guest run and closes any slots the guest left open on the way out. */
#define WASM_PREOPEN_FD 3u
#define WASM_FIRST_FILE_FD 4u
struct wasm_file_fd {
  struct vfs_file f;
  uint64_t off;
  bool used;
  bool is_dir;
  moosk::string dir_path; /* absolute path when is_dir */
};
static struct wasm_file_fd
    g_wasm_fds[WASM_MAX_FILE_FDS] MOOSK_GUARDED_BY(g_wasm_args_lock);
/* the preopen fd 3's own directory handle (for fd-readdir/fd-filestat-get
 * on fd 3), opened per invocation on the VFS root */
static struct vfs_file g_wasm_preopen MOOSK_GUARDED_BY(g_wasm_args_lock);
static bool g_wasm_preopen_open MOOSK_GUARDED_BY(g_wasm_args_lock);

/* WASI socket fds live above the file fds (0-2 = stdio, 3 = preopen,
 * 4..4+WASM_MAX_FILE_FDS = files). Each maps to one engine TCP handle;
 * the table size mirrors MAX_TCP_SOCKETS in lib/net (netrs.h is only
 * generated with the net driver, so the constant is repeated here).
 * Socket fds carry data through the plain fd-read/fd-write/fd-close ops. */
#define WASM_FIRST_SOCKET_FD 64u
#define WASM_MAX_SOCKET_FDS cfg::wasm_max_socket_fds
#define WASM_SOCK_WAIT_MS cfg::wasm_sock_wait_ms
struct wasm_sock_fd {
  bool used;
  int handle; /* engine TCP handle, -1 = created but not connected/listening */
};
static struct wasm_sock_fd
    g_wasm_socks[WASM_MAX_SOCKET_FDS] MOOSK_GUARDED_BY(g_wasm_args_lock);

/* wasip2 oflags / rights bits (only the ones the VFS can honor) */
#define WASI2_OFLAG_CREAT 1u
#define WASI2_OFLAG_DIRECTORY 2u
#define WASI2_OFLAG_EXCL 4u
#define WASI2_OFLAG_TRUNC 8u
#define WASI2_RIGHT_FD_READ (1ull << 1)
#define WASI2_RIGHT_FD_WRITE (1ull << 6)

/* WASI errno values (the shared WASI errno list — preview1 and preview2 use
 * the same numbering; mirrors wasi::errno in the wasm crate, which is Rust
 * and cannot be included from C++) */
static constexpr uint32_t WASI_EACCES = 2;
static constexpr uint32_t WASI_EBADF = 8;
static constexpr uint32_t WASI_EEXIST = 20;
static constexpr uint32_t WASI_EFAULT = 21;
static constexpr uint32_t WASI_EINVAL = 28;
static constexpr uint32_t WASI_EIO = 29;
static constexpr uint32_t WASI_EISDIR = 31;
static constexpr uint32_t WASI_ENAMETOOLONG = 37;
static constexpr uint32_t WASI_ENOENT = 44;
static constexpr uint32_t WASI_ENOMEM = 48;
static constexpr uint32_t WASI_ENOSPC = 51;
static constexpr uint32_t WASI_ENOSYS = 52;
static constexpr uint32_t WASI_ENOTDIR = 54;
static constexpr uint32_t WASI_ENOTEMPTY = 55;
static constexpr uint32_t WASI_ERANGE = 68;

/* map a VFS error (negative MOOSK_E*) to a WASI errno */
static uint32_t wasi_err_from_vfs(int e) {
  if (e == 0)
    return 0;
  switch (e) {
  case MOOSK_ENOENT:
    return WASI_ENOENT;
  case MOOSK_EACCES:
  case MOOSK_EPERM:
    return WASI_EACCES;
  case MOOSK_EISDIR:
    return WASI_EISDIR;
  case MOOSK_EBADF:
    return WASI_EBADF;
  case MOOSK_EEXIST:
    return WASI_EEXIST;
  case MOOSK_EFAULT:
    return WASI_EFAULT;
  case MOOSK_EINVAL:
    return WASI_EINVAL;
  case MOOSK_EIO:
    return WASI_EIO;
  case MOOSK_ENAMETOOLONG:
    return WASI_ENAMETOOLONG;
  case MOOSK_ERANGE:
    return WASI_ERANGE;
  case MOOSK_ENOMEM:
    return WASI_ENOMEM;
  case MOOSK_ENOSPC:
    return WASI_ENOSPC;
  case MOOSK_ENOSYS:
    return WASI_ENOSYS;
  case MOOSK_ENOTEMPTY:
    return WASI_ENOTEMPTY;
  default:
    return WASI_EIO;
  }
}

uint32_t k_wasi_write(uint32_t fd, const uint8_t *buf, size_t len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
#if MOOSK_CFG_DRIVERS_NET
  if (fd >= WASM_FIRST_SOCKET_FD) {
    if (fd >= WASM_FIRST_SOCKET_FD + WASM_MAX_SOCKET_FDS)
      return WASI_EBADF;
    struct wasm_sock_fd *s = &g_wasm_socks[fd - WASM_FIRST_SOCKET_FD];
    if (!s->used || s->handle < 0)
      return WASI_EBADF;
    int n = net::net_tcp_send_wait(s->handle, buf, (uint32_t)len,
                                   WASM_SOCK_WAIT_MS);
    return n == (int)len ? 0 : WASI_EIO;
  }
#endif
  if (fd >= WASM_FIRST_FILE_FD) {
    if (fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
      return WASI_EBADF;
    struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
    if (!s->used)
      return 8;
    long r = vfs_write(&s->f, buf, len, s->off);
    if (r < 0)
      return WASI_EIO;
    s->off += (uint64_t)r;
    return 0;
  }
  struct console *c = sched_con();
  if (!c || fd > 2)
    return WASI_EBADF;
  { /* whole buffer: a print region, see console.hh */
    moosk::guard<sleep_lock> g(&c->tx);
    for (size_t i = 0; i < len; i++)
      con_putc(c, (char)buf[i]);
  }
  return 0;
}

int64_t k_wasi_read(uint32_t fd, uint8_t *buf, size_t len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
#if MOOSK_CFG_DRIVERS_NET
  if (fd >= WASM_FIRST_SOCKET_FD) {
    if (fd >= WASM_FIRST_SOCKET_FD + WASM_MAX_SOCKET_FDS)
      return -(int)WASI_EBADF;
    struct wasm_sock_fd *s = &g_wasm_socks[fd - WASM_FIRST_SOCKET_FD];
    if (!s->used || s->handle < 0)
      return -(int)WASI_EBADF;
    /* blocks until data arrives; a closed peer reads as EOF (0) */
    int n = net::net_tcp_recv_wait(s->handle, buf, (uint32_t)len,
                                   WASM_SOCK_WAIT_MS);
    return n > 0 ? (int64_t)n : 0;
  }
#endif
  if (fd >= WASM_FIRST_FILE_FD) {
    if (fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
      return -(int)WASI_EBADF;
    struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
    if (!s->used)
      return -8;
    long r = vfs_read(&s->f, buf, len, s->off);
    if (r < 0)
      return -(int)WASI_EIO;
    s->off += (uint64_t)r;
    return (int64_t)r;
  }
  struct console *c = sched_con();
  if (!c || fd > 0)
    return -(int)WASI_EBADF;
  /* non-blocking: drain what is pending, 0 = no input (callers like the
   * snake game poll stdin in their loop; a blocking read here would stall
   * them before their first frame) */
  size_t i = 0;
  while (i < len) {
    int ch = con_getc_nb(c);
    if (ch < 0)
      break;
    buf[i++] = (uint8_t)ch;
  }
  return (int64_t)i;
}

uint32_t k_wasi_close(uint32_t fd) MOOSK_REQUIRES(&g_wasm_args_lock) {
#if MOOSK_CFG_DRIVERS_NET
  if (fd >= WASM_FIRST_SOCKET_FD) {
    if (fd >= WASM_FIRST_SOCKET_FD + WASM_MAX_SOCKET_FDS)
      return WASI_EBADF;
    struct wasm_sock_fd *s = &g_wasm_socks[fd - WASM_FIRST_SOCKET_FD];
    if (!s->used)
      return WASI_EBADF;
    if (s->handle >= 0)
      net::net_tcp_close(s->handle);
    s->used = false;
    s->handle = -1;
    return 0;
  }
#endif
  if (fd < WASM_FIRST_FILE_FD)
    return 0;
  if (fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
    return WASI_EBADF;
  struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
  if (!s->used)
    return 8;
  int r = vfs_close(&s->f);
  s->used = false;
  return wasi_err_from_vfs(r);
}

uint32_t k_wasi_seek(uint32_t fd, int64_t offset, uint8_t whence,
                     uint64_t *new_offset) MOOSK_REQUIRES(&g_wasm_args_lock) {
#if MOOSK_CFG_DRIVERS_NET
  if (fd >= WASM_FIRST_SOCKET_FD)
    return WASI_EINVAL; /* sockets are not seekable */
#endif
  if (fd < WASM_FIRST_FILE_FD)
    return WASI_ENOSYS; /* console is not seekable */
  if (fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
    return WASI_EBADF;
  struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
  if (!s->used)
    return 8;
  uint64_t base;
  switch (whence) {
  case 0: /* SET */
    base = 0;
    break;
  case 1: /* CUR */
    base = s->off;
    break;
  case 2: { /* END */
    struct vfs_stat st;
    if (vfs_fstat(&s->f, &st))
      return WASI_EIO;
    base = st.size;
    break;
  }
  default:
    return WASI_EINVAL;
  }
  int64_t newoff = (int64_t)base + offset;
  if (newoff < 0)
    return WASI_EINVAL;
  s->off = (uint64_t)newoff;
  *new_offset = s->off;
  return 0;
}

/* dirfd handling (the preopen fd 3 plus every directory fd the guest
 * opened via path-open)*/
/* a dirfd's handle + absolute base path; EBADF for a bad fd, ENOTDIR for an
 * open non-directory fd */
static uint32_t dir_fd_parts(uint32_t fd, struct vfs_file **f_out,
                             moosk::strref *base_out)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  if (fd == WASM_PREOPEN_FD) {
    if (!g_wasm_preopen_open)
      return WASI_EBADF;
    *f_out = &g_wasm_preopen;
    *base_out = moosk::strref{"/", 1};
    return 0;
  }
  if (fd < WASM_FIRST_FILE_FD || fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
    return WASI_EBADF;
  struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
  if (!s->used)
    return WASI_EBADF;
  if (!s->is_dir)
    return WASI_ENOTDIR;
  *f_out = &s->f;
  *base_out = s->dir_path.ref();
  return 0;
}

/* resolve a guest path against a dirfd to an absolute VFS path */
static uint32_t wasi_resolve(uint32_t dir_fd, moosk::strref rel,
                             moosk::string &out)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  struct vfs_file *f;
  moosk::strref base;
  uint32_t e = dir_fd_parts(dir_fd, &f, &base);
  if (e)
    return e;
  if (vfs_path_join(out, base, rel) < 0)
    return WASI_EINVAL;
  return 0;
}

/* vfs_stat mode bits (VFS_S_IFMT/VFS_S_IFDIR/VFS_S_IFREG) come from vfs.hh */

/* wasip2 filetype values (mirrors wasi::filetype in the wasm crate) */
static constexpr uint8_t WASI_FTYPE_UNKNOWN = 0;
static constexpr uint8_t WASI_FTYPE_DIRECTORY = 3;
static constexpr uint8_t WASI_FTYPE_REGULAR = 7;

/* wasip2 filetype from a vfs_stat mode (tmpfs reports plain files as mode 0,
 * not S_IFREG, so 0 counts as regular here) */
static uint8_t vfs_mode_filetype(uint32_t mode) {
  uint32_t m = mode & VFS_S_IFMT;
  if (m == VFS_S_IFDIR)
    return WASI_FTYPE_DIRECTORY;
  if (m == 0 || m == VFS_S_IFREG)
    return WASI_FTYPE_REGULAR;
  return WASI_FTYPE_UNKNOWN;
}

/* preview2 path-open: `dir_fd` is the preopen (fd 3 = "/") or any directory
 * fd from a previous path-open with OFLAG_DIRECTORY; the path is resolved
 * against it. EXCL is a pre-check + create (not atomic — pragmatic), TRUNC
 * truncates the opened fd to 0, DIRECTORY yields a new dirfd. */
uint32_t k_wasi_path_open(uint32_t dir_fd, const uint8_t *path, size_t path_len,
                          uint32_t oflags, uint64_t rights_base,
                          uint32_t fdflags, uint32_t *out_fd)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  (void)fdflags;
  moosk::string abs;
  moosk::strref pathref{(const char *)path, (unsigned)path_len};
  uint32_t e = wasi_resolve(dir_fd, pathref, abs);
  if (e)
    return e;
  moosk::strref absref = abs.ref();
  uint32_t flags;
  if (oflags & WASI2_OFLAG_DIRECTORY) {
    flags = VFS_O_RDONLY | VFS_O_DIRECTORY; /* a dirfd ignores access mode */
  } else {
    flags = VFS_O_RDONLY;
    if ((rights_base & WASI2_RIGHT_FD_READ) &&
        (rights_base & WASI2_RIGHT_FD_WRITE))
      flags = VFS_O_RDWR;
    else if (rights_base & WASI2_RIGHT_FD_WRITE)
      flags = VFS_O_WRONLY;
    if (oflags & WASI2_OFLAG_CREAT)
      flags |= VFS_O_CREAT;
    if (oflags & WASI2_OFLAG_EXCL) {
      /* O_EXCL without O_CREAT is invalid; with it, an existing file fails */
      if (!(oflags & WASI2_OFLAG_CREAT))
        return WASI_EINVAL;
      struct vfs_stat st;
      if (vfs_stat(absref, &st) == 0)
        return WASI_EEXIST;
    }
  }
  int slot = -1;
  for (unsigned i = 0; i < WASM_MAX_FILE_FDS; i++)
    if (!g_wasm_fds[i].used) {
      slot = i;
      break;
    }
  if (slot < 0)
    return WASI_ENOSPC; /* fd table full */
  struct vfs_file f;
  int r = vfs_open(absref, flags, &f);
  if (r)
    return wasi_err_from_vfs(r);
  /* TRUNC truncates the fd we just opened: a missing file without CREAT
   * already failed in vfs_open */
  if (oflags & WASI2_OFLAG_TRUNC) {
    r = vfs_ftruncate(&f, 0);
    if (r) {
      vfs_close(&f);
      return wasi_err_from_vfs(r);
    }
  }
  g_wasm_fds[slot].f = f;
  g_wasm_fds[slot].off = 0;
  g_wasm_fds[slot].used = true;
  g_wasm_fds[slot].is_dir = (oflags & WASI2_OFLAG_DIRECTORY) != 0;
  if (g_wasm_fds[slot].is_dir)
    g_wasm_fds[slot].dir_path = abs;
  *out_fd = WASM_FIRST_FILE_FD + (uint32_t)slot;
  return 0;
}

/* preview2 fd-readdir: one entry at `cookie`; *out_len == 0 = end of dir */
uint32_t k_wasi_dir_read(uint32_t fd, uint64_t cookie, uint8_t *name,
                         size_t name_cap, uint64_t *out_next,
                         uint8_t *out_ftype, size_t *out_len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  struct vfs_file *f;
  moosk::strref base;
  uint32_t e = dir_fd_parts(fd, &f, &base);
  if (e)
    return e;
  long n = vfs_readdir(f, &cookie, (char *)name, name_cap);
  if (n < 0)
    return wasi_err_from_vfs((int)n);
  if (n == 0) {
    *out_len = 0;
    return 0;
  }
  *out_next = cookie;
  *out_len = (size_t)n;
  /* the filetype needs a stat of the child (readdir returns only the name) */
  moosk::string child;
  uint8_t ft = 0; /* UNKNOWN */
  if (vfs_path_join(child, base,
                    moosk::strref{(const char *)name, (unsigned)n}) >= 0) {
    struct vfs_stat st;
    if (vfs_stat(child.ref(), &st) == 0)
      ft = vfs_mode_filetype(st.mode);
  }
  *out_ftype = ft;
  return 0;
}

/* fill a wasip2 filestat from a vfs_stat (no ino/times in the VFS: 0) */
static void fill_filestat(const struct vfs_stat *st, MoosWASMFilestat *out) {
  memset(out, 0, sizeof(*out));
  out->filetype = vfs_mode_filetype(st->mode);
  out->nlink = 1;
  out->size = st->size;
}

uint32_t k_wasi_fd_filestat_get(uint32_t fd, MoosWASMFilestat *out)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  struct vfs_file *f;
  moosk::strref base;
  uint32_t e = dir_fd_parts(fd, &f, &base);
  if (e == WASI_ENOTDIR) {
    /* a regular file fd is fine for fd-filestat-get: only the handle is
     * needed, not the dirfd base */
    if (fd < WASM_FIRST_FILE_FD || fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
      return 8;
    struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
    if (!s->used)
      return 8;
    f = &s->f;
  } else if (e) {
    return e;
  }
  struct vfs_stat st;
  int r = vfs_fstat(f, &st);
  if (r)
    return wasi_err_from_vfs(r);
  fill_filestat(&st, out);
  return 0;
}

/* preview2 fd-filestat-set-size: truncate (or grow) the open file `fd`, which
 * is the VFS's real truncate op (vfs_ftruncate). Only an fd that names no open
 * file is EBADF; a descriptor that is valid but has no size (stdio, a socket)
 * is ENOSYS and the preopen is EISDIR, because EBADF would name the wrong
 * condition. A backend without a truncate op (a pipe) is ENOSYS from the VFS.
 */
uint32_t k_wasi_fd_filestat_set_size(uint32_t fd, uint64_t size)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
#if MOOSK_CFG_DRIVERS_NET
  if (fd >= WASM_FIRST_SOCKET_FD)
    return WASI_ENOSYS; /* a socket has no size to set */
#endif
  if (fd == WASM_PREOPEN_FD)
    return WASI_EISDIR; /* the preopen handle is a directory */
  if (fd < WASM_FIRST_FILE_FD)
    return WASI_ENOSYS; /* stdio: a valid descriptor, but it has no size */
  if (fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
    return WASI_EBADF;
  struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
  if (!s->used)
    return WASI_EBADF;
  int r = vfs_ftruncate(&s->f, size);
  return r ? wasi_err_from_vfs(r) : 0;
}

uint32_t k_wasi_path_filestat_get(uint32_t dir_fd, uint32_t flags,
                                  const uint8_t *path, size_t path_len,
                                  MoosWASMFilestat *out)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  (void)flags; /* no symlinks: SYMLINK_FOLLOW changes nothing */
  moosk::string abs;
  uint32_t e = wasi_resolve(
      dir_fd, moosk::strref{(const char *)path, (unsigned)path_len}, abs);
  if (e)
    return e;
  struct vfs_stat st;
  int r = vfs_stat(abs.ref(), &st);
  if (r)
    return wasi_err_from_vfs(r);
  fill_filestat(&st, out);
  return 0;
}

uint32_t k_wasi_path_create_directory(uint32_t dir_fd, const uint8_t *path,
                                      size_t path_len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  moosk::string abs;
  uint32_t e = wasi_resolve(
      dir_fd, moosk::strref{(const char *)path, (unsigned)path_len}, abs);
  if (e)
    return e;
  return wasi_err_from_vfs(vfs_mkdir(abs.ref()));
}

/* shared body of path-unlink-file / path-remove-directory: the leaf type
 * decides which of the two it is allowed to remove */
static uint32_t path_remove(uint32_t dir_fd, const uint8_t *path,
                            size_t path_len, bool want_dir)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  moosk::string abs;
  uint32_t e = wasi_resolve(
      dir_fd, moosk::strref{(const char *)path, (unsigned)path_len}, abs);
  if (e)
    return e;
  struct vfs_stat st;
  int r = vfs_stat(abs.ref(), &st);
  if (r)
    return wasi_err_from_vfs(r);
  bool is_dir = (st.mode & VFS_S_IFMT) == VFS_S_IFDIR;
  if (is_dir != want_dir)
    return is_dir ? WASI_EISDIR : WASI_ENOTDIR;
  r = want_dir ? vfs_rmdir(abs.ref()) : vfs_unlink(abs.ref());
  return wasi_err_from_vfs(r);
}

uint32_t k_wasi_path_unlink_file(uint32_t dir_fd, const uint8_t *path,
                                 size_t path_len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  return path_remove(dir_fd, path, path_len, false);
}

uint32_t k_wasi_path_remove_directory(uint32_t dir_fd, const uint8_t *path,
                                      size_t path_len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  return path_remove(dir_fd, path, path_len, true);
}

/* rename of two absolute VFS paths over the public vfs_rename: backends
 * with a rename op (tmpfs) do it atomically with replace/TRUNC semantics;
 * the rest get the VFS's streamed copy+unlink fallback (regular files
 * only, dirs -> ENOSYS). */
static int wasi_rename_abs(moosk::strref oldp, moosk::strref newp) {
  return vfs_rename(oldp, newp);
}

uint32_t k_wasi_path_rename(uint32_t old_dir_fd, const uint8_t *old_path,
                            size_t old_len, uint32_t new_dir_fd,
                            const uint8_t *new_path, size_t new_len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  moosk::string old_abs, new_abs;
  uint32_t e = wasi_resolve(
      old_dir_fd, moosk::strref{(const char *)old_path, (unsigned)old_len},
      old_abs);
  if (e)
    return e;
  e = wasi_resolve(new_dir_fd,
                   moosk::strref{(const char *)new_path, (unsigned)new_len},
                   new_abs);
  if (e)
    return e;
  return wasi_err_from_vfs(wasi_rename_abs(old_abs.ref(), new_abs.ref()));
}

/* wasip2 `wasi:io/poll` wire layout (mirrors wasi::poll in the wasm crate):
 * subscription = u64 userdata @0, u8 kind @8, pad, 32-byte union @16 — clock
 * {u32 clock_id, u64 timeout, u64 precision, u16 flags}, fd_read/fd_write
 * {u32 fd}; event = u64 userdata @0, u16 error @8, u8 kind @10, pad,
 * fd_readwrite {u64 nbytes, u16 flags} @16. */
struct wasi2_subscription {
  uint64_t userdata;
  uint8_t kind; /* 0 = clock, 1 = fd_read, 2 = fd_write */
  uint8_t _pad0[7];
  union {              /* @16 */
    uint32_t clock_id; /* clock */
    uint32_t fd;       /* fd_read / fd_write */
  } u;
  uint64_t timeout; /* clock @24 */
  uint64_t precision;
  uint16_t flags; /* clock @40: bit0 = abstime */
  uint8_t _pad1[6];
};
struct wasi2_event {
  uint64_t userdata;
  uint16_t error;
  uint8_t kind;
  uint8_t _pad0[5];
  uint64_t nbytes; /* fd_readwrite @16 */
  uint16_t flags;  /* fd_readwrite @24: bit0 = hangup */
  uint8_t _pad1[6];
};
static_assert(sizeof(struct wasi2_subscription) == 48);
static_assert(sizeof(struct wasi2_event) == 32);

#define WASI2_SUB_CLOCK 0u
#define WASI2_SUB_FD_READ 1u
#define WASI2_SUB_FD_WRITE 2u
#define WASI2_SUB_CLOCK_ABSTIME 1u
#define WASI2_EVENT_FD_HANGUP 1u

static constexpr uint64_t NS_PER_MS = 1000000ull;

uint64_t k_wasi_now_nanos(uint32_t) { return time_uptime_ms() * NS_PER_MS; }

/* preview2 wasi:io/poll poll-oneoff over the kernel poll machinery: fd
 * subscriptions become moosk_kpoll entries (console for stdio, the open
 * vfs_file for file fds, POLLNVAL for bad ones), clock subscriptions set
 * the wait deadline (relative, or absolute when FLAG_CLOCK_ABSTIME — both
 * clock domains read as the uptime clock in-kernel). Returns SUCCESS with
 * one event per ready subscription, or a WASI errno. */
uint32_t k_wasi_poll_oneoff(const uint8_t *subs_buf, size_t subs_len,
                            uint8_t *events_buf, size_t events_cap,
                            size_t *nevents) MOOSK_REQUIRES(&g_wasm_args_lock) {
  if (subs_len == 0 || subs_len % sizeof(struct wasi2_subscription) != 0)
    return WASI_EINVAL;
  unsigned nsubs = (unsigned)(subs_len / sizeof(struct wasi2_subscription));
  if (nsubs > MOOSK_KPOLL_MAX_ENTS ||
      events_cap < (size_t)nsubs * sizeof(struct wasi2_event))
    return WASI_EINVAL;
  const struct wasi2_subscription *subs =
      (const struct wasi2_subscription *)subs_buf;
  struct console *con = sched_con();
  uint64_t now = k_wasi_now_nanos(0);

  struct moosk_kpoll_ent ents[MOOSK_KPOLL_MAX_ENTS];
  unsigned ent_of[MOOSK_KPOLL_MAX_ENTS];   /* sub index -> ent index */
  uint64_t deadline[MOOSK_KPOLL_MAX_ENTS]; /* ns, valid when is_clock[] */
  bool is_clock[MOOSK_KPOLL_MAX_ENTS];
  unsigned nfds = 0;
  bool have_deadline = false;
  uint64_t min_deadline = 0;
  for (unsigned i = 0; i < nsubs; i++) {
    const struct wasi2_subscription *s = &subs[i];
    is_clock[i] = false;
    if (s->kind == WASI2_SUB_CLOCK) {
      /* 2/3 (cpu-time clocks) read as the uptime clock in-kernel */
      is_clock[i] = true;
      if (s->flags & WASI2_SUB_CLOCK_ABSTIME)
        deadline[i] = s->timeout;
      else if (s->timeout > UINT64_MAX - now)
        deadline[i] = UINT64_MAX; /* saturate: effectively never */
      else
        deadline[i] = now + s->timeout;
      if (!have_deadline || deadline[i] < min_deadline) {
        min_deadline = deadline[i];
        have_deadline = true;
      }
      continue;
    }
    if (s->kind != WASI2_SUB_FD_READ && s->kind != WASI2_SUB_FD_WRITE)
      return WASI_EINVAL;
    ent_of[i] = nfds;
    struct moosk_kpoll_ent *e = &ents[nfds++];
    e->events = s->kind == WASI2_SUB_FD_READ ? MOOSK_POLLIN : MOOSK_POLLOUT;
    e->revents = 0;
    e->f = NULL;
    e->con = NULL;
    uint32_t fd = s->u.fd;
    if (fd == 0)
      e->kind = MOOSK_KPOLL_STDIN, e->con = con;
    else if (fd == 1 || fd == 2)
      e->kind = MOOSK_KPOLL_STDOUT;
    else if (fd == WASM_PREOPEN_FD && g_wasm_preopen_open)
      e->kind = MOOSK_KPOLL_VFS, e->f = &g_wasm_preopen;
    else if (fd >= WASM_FIRST_FILE_FD &&
             fd < WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS &&
             g_wasm_fds[fd - WASM_FIRST_FILE_FD].used)
      e->kind = MOOSK_KPOLL_VFS, e->f = &g_wasm_fds[fd - WASM_FIRST_FILE_FD].f;
    else
      e->kind = MOOSK_KPOLL_BAD; /* POLLNVAL, not an error */
  }

  long timeout_ms = -1; /* no clock sub: wait forever */
  if (have_deadline) {
    if (min_deadline <= now)
      timeout_ms = 0;
    else {
      uint64_t ms = (min_deadline - now + NS_PER_MS - 1) / NS_PER_MS;
      timeout_ms = ms > (uint64_t)UINT32_MAX ? -1 : (long)ms;
    }
  }
  long ready = moos_kpoll(ents, nfds, timeout_ms);
  if (ready < 0)
    return wasi_err_from_vfs((int)ready);

  uint64_t now2 = k_wasi_now_nanos(0);
  unsigned nev = 0;
  for (unsigned i = 0; i < nsubs; i++) {
    const struct wasi2_subscription *s = &subs[i];
    struct wasi2_event *ev =
        (struct wasi2_event *)(events_buf + (size_t)nev * sizeof(*ev));
    bool fire = false;
    unsigned rev = 0;
    if (s->kind == WASI2_SUB_CLOCK) {
      fire = is_clock[i] && deadline[i] <= now2;
    } else {
      rev = ents[ent_of[i]].revents;
      fire = rev != 0;
    }
    if (!fire)
      continue;
    memset(ev, 0, sizeof(*ev));
    ev->userdata = s->userdata;
    ev->kind = s->kind;
    if (s->kind != WASI2_SUB_CLOCK) {
      if (rev & MOOSK_POLLNVAL)
        ev->error = WASI_EBADF;
      else if (rev & MOOSK_POLLERR)
        ev->error = WASI_EIO;
      /* the VFS has no byte-count query: 1 = at least one byte op ready */
      ev->nbytes = (rev & (MOOSK_POLLIN | MOOSK_POLLOUT)) ? 1 : 0;
      if (rev & MOOSK_POLLHUP)
        ev->flags = WASI2_EVENT_FD_HANGUP;
    }
    nev++;
  }
  *nevents = nev;
  return 0;
}

/* wasip2 `wasi:sockets` TCP ops over the smoltcp engine (kernel/net*'s
 * blocking helpers). Socket fds are table slots above WASM_FIRST_SOCKET_FD;
 * with the net driver off every op answers ENOSYS (create still hands out
 * a slot, close frees it). */

/* socket address arg: 4 raw IPv4 octets, or a dotted quad ("10.0.2.2") */
static uint32_t sock_addr(const uint8_t *p, size_t len, uint32_t *out_ip) {
  if (len == 4) {
    *out_ip = ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) |
              ((uint32_t)p[2] << 8) | (uint32_t)p[3];
    return 0;
  }
  if (net::net_parse_ipv4(moosk::strref{(const char *)p, (unsigned)len},
                          out_ip))
    return 0;
  return WASI_EINVAL;
}

uint32_t k_wasi_sock_tcp_create(uint32_t family, uint32_t *out_fd)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  /* wasip2 address-family: 0 = unspecified, 1 = ipv4, 2 = ipv6 (none) */
  if (family > 1)
    return WASI_EINVAL;
  for (unsigned i = 0; i < WASM_MAX_SOCKET_FDS; i++)
    if (!g_wasm_socks[i].used) {
      g_wasm_socks[i].used = true;
      g_wasm_socks[i].handle = -1;
      *out_fd = WASM_FIRST_SOCKET_FD + i;
      return 0;
    }
  return WASI_ENOSPC;
}

uint32_t k_wasi_sock_tcp_connect(uint32_t fd, const uint8_t *addr,
                                 size_t addr_len, uint16_t port)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  if (fd < WASM_FIRST_SOCKET_FD ||
      fd >= WASM_FIRST_SOCKET_FD + WASM_MAX_SOCKET_FDS)
    return WASI_EBADF;
  struct wasm_sock_fd *s = &g_wasm_socks[fd - WASM_FIRST_SOCKET_FD];
  if (!s->used)
    return WASI_EBADF;
  if (s->handle >= 0)
    return WASI_EINVAL; /* already connected/listening */
#if !MOOSK_CFG_DRIVERS_NET
  return WASI_ENOSYS;
#else
  uint32_t ip;
  uint32_t e = sock_addr(addr, addr_len, &ip);
  if (e)
    return e;
  int h = net::net_tcp_connect_wait(ip, port, WASM_SOCK_WAIT_MS);
  if (h < 0)
    return WASI_EIO;
  s->handle = h;
  return 0;
#endif
}

uint32_t k_wasi_sock_tcp_listen(uint32_t fd, uint16_t port, uint32_t backlog)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  (void)backlog; /* smoltcp: one connection per listen socket */
  if (fd < WASM_FIRST_SOCKET_FD ||
      fd >= WASM_FIRST_SOCKET_FD + WASM_MAX_SOCKET_FDS)
    return WASI_EBADF;
  struct wasm_sock_fd *s = &g_wasm_socks[fd - WASM_FIRST_SOCKET_FD];
  if (!s->used)
    return WASI_EBADF;
  if (s->handle >= 0)
    return WASI_EINVAL;
#if !MOOSK_CFG_DRIVERS_NET
  return WASI_ENOSYS;
#else
  int h = net::net_tcp_listen(port, false);
  if (h < 0)
    return WASI_EIO;
  s->handle = h;
  return 0;
#endif
}

uint32_t k_wasi_sock_tcp_accept(uint32_t fd, uint32_t *out_fd)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  if (fd < WASM_FIRST_SOCKET_FD ||
      fd >= WASM_FIRST_SOCKET_FD + WASM_MAX_SOCKET_FDS)
    return WASI_EBADF;
  unsigned listen_idx = fd - WASM_FIRST_SOCKET_FD;
  struct wasm_sock_fd *s = &g_wasm_socks[listen_idx];
  if (!s->used || s->handle < 0)
    return WASI_EBADF;
#if !MOOSK_CFG_DRIVERS_NET
  return WASI_ENOSYS;
#else
  int h = net::net_tcp_accept_wait(s->handle, WASM_SOCK_WAIT_MS);
  if (h < 0)
    return WASI_EIO;
  /* the listener became the connection: hand the engine handle to a fresh
   * fd and consume the listen fd */
  for (unsigned i = 0; i < WASM_MAX_SOCKET_FDS; i++)
    if (!g_wasm_socks[i].used) {
      g_wasm_socks[i].used = true;
      g_wasm_socks[i].handle = h;
      g_wasm_socks[listen_idx].used = false;
      g_wasm_socks[listen_idx].handle = -1;
      *out_fd = WASM_FIRST_SOCKET_FD + i;
      return 0;
    }
  net::net_tcp_close(h); /* no fd slot left for the accepted connection */
  return WASI_ENOSPC;
#endif
}

void k_wasi_random(uint8_t *buf, size_t len) {
#if MOOSK_CFG_DRIVERS_VRNG
  if (hal::virtio_rng::vrng_available()) {
    hal::virtio_rng::vrng_read(buf, (uint32_t)len);
    return;
  }
#endif
  /* HACK: fixed-seed xorshift fallback when no virtio-rng device is present */
  static uint32_t seed = 0x9e3779b9u;
  for (size_t i = 0; i < len; i++) {
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    buf[i] = (uint8_t)seed;
  }
}

/* called from guest host-calls while cmd_run_wasm holds the args lock
 * across the whole invoke */
uint32_t k_wasi_args_count(void) MOOSK_REQUIRES(&g_wasm_args_lock) {
  return g_wasm_nargs;
}
size_t k_wasi_arg_len(uint32_t i) MOOSK_REQUIRES(&g_wasm_args_lock) {
  return i < g_wasm_nargs ? g_wasm_arglen[i] : 0;
}
void k_wasi_arg_copy(uint32_t i, uint8_t *buf, size_t len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  if (i < g_wasm_nargs && len <= g_wasm_arglen[i])
    memcpy(buf, g_wasm_args[i], len);
}
uint32_t k_wasi_environ_count(void) { return 0; }
size_t k_wasi_environ_len(uint32_t) { return 0; }
void k_wasi_environ_copy(uint32_t, uint8_t *, size_t) {}

/* moos.* host ops: the framebuffer (bochs-display or virtio-gpu). The
 * wasm side grows its linear memory by fb_size (moos.fb_map) and hands
 * frames back here. */
uint32_t k_moos_fb_size(void) {
#if MOOSK_CFG_DRIVERS_GPU
  struct fb f;
  if (moos::fb_get(&f) == 0)
    return f.stride * f.height;
#endif
  return 0;
}

uint64_t k_moos_fb_dims(void) {
#if MOOSK_CFG_DRIVERS_GPU
  struct fb f;
  if (moos::fb_get(&f) == 0)
    return ((uint64_t)f.width << 32) | f.height;
#endif
  return 0;
}

uint32_t k_moos_fb_flush(const uint8_t *src, uint32_t len) {
#if MOOSK_CFG_DRIVERS_GPU
  struct fb f;
  if (moos::fb_get(&f) != 0)
    return WASI_EIO;
  if (len != f.stride * f.height)
    return WASI_EINVAL; /* fb frame size mismatch */
  memcpy(f.base, src, len);
  return moos::fb_flush() == 0 ? 0 : 29;
#else
  (void)src;
  (void)len;
  return WASI_ENOSYS;
#endif
}

const MoosWASMOps k_wasm_ops = {
    .version = MOOS_WASM_OPS_VERSION,
    .alloc = k_alloc,
    .dealloc = k_dealloc,
    .code_alloc = k_code_alloc,
    .code_protect = k_code_protect,
    .code_free = k_code_free,
    .wasi =
        {
            .version = WASI_OPS_VERSION,
            .write = k_wasi_write,
            .read = k_wasi_read,
            .close = k_wasi_close,
            .seek = k_wasi_seek,
            .now_nanos = k_wasi_now_nanos,
            .random = k_wasi_random,
            .args_count = k_wasi_args_count,
            .arg_len = k_wasi_arg_len,
            .arg_copy = k_wasi_arg_copy,
            .environ_count = k_wasi_environ_count,
            .environ_len = k_wasi_environ_len,
            .environ_copy = k_wasi_environ_copy,
            .path_open = k_wasi_path_open,
            .dir_read = k_wasi_dir_read,
            .fd_filestat_get = k_wasi_fd_filestat_get,
            .path_filestat_get = k_wasi_path_filestat_get,
            .fd_filestat_set_size = k_wasi_fd_filestat_set_size,
            .path_create_directory = k_wasi_path_create_directory,
            .path_unlink_file = k_wasi_path_unlink_file,
            .path_remove_directory = k_wasi_path_remove_directory,
            .path_rename = k_wasi_path_rename,
            .poll_oneoff = k_wasi_poll_oneoff,
            .sock_tcp_create = k_wasi_sock_tcp_create,
            .sock_tcp_connect = k_wasi_sock_tcp_connect,
            .sock_tcp_listen = k_wasi_sock_tcp_listen,
            .sock_tcp_accept = k_wasi_sock_tcp_accept,
        },
    .moos =
        {
            .version = MOOS_OPS_VERSION,
            .fb_size = k_moos_fb_size,
            .fb_dims = k_moos_fb_dims,
            .fb_flush = k_moos_fb_flush,
        },
};

/*
 * run-wasm spawns a PLAIN kernel task (same task machinery as everything
 * else) that loads and runs the guest; the invoking shell waits for it,
 * foreground, exactly like the `run` command waits for a user ELF. The
 * per-invocation state lives in the heap wasm_run the task captures. The
 * global args/fd tables stay global because the engine's ops table is a
 * single static (the wasm crate's C API has no per-ctx user pointer), so
 * one guest runs at a time: the wasm task holds g_wasm_args_lock across
 * the guest run (the guest runs BKL-free, so the BKL no longer
 * serializes this). */

struct wasm_run {
  moosk::string path;                /* argv[1]: the module file to load */
  moosk::string args[WASM_MAX_ARGS]; /* guest argv: [0] = the module path */
  unsigned nargs = 0;
  bool use_jit = false;
  int rc = 1;
};

/* the spawned wasm task's entry: load the module from the VFS and run it
 * in kernel space through the Rust engine */
static void wasm_run_task(struct wasm_run *wr) {
  struct console *con = sched_con(); /* the invoking shell's console */
  moosk::string abs;
  moosk::strref absref;
  long abslen;
  struct vfs_file f;
  struct vfs_stat st;
  MoosWASMCtx *ctx = NULL;
  MoosWASMModule *m = NULL;
  MoosWASMInstance *in = NULL;
  uint8_t *buf = NULL;
  uint64_t off = 0;
  size_t total = 0;
  int f_open = 0;
  int rc = 1;

  /* one in-flight guest at a time (see above): held until the invoke
   * has returned */
  moosk::guard<sleep_lock> g(&g_wasm_args_lock);
  /* argv[0] for the guest = the module path; further positional args are
   * passed through (e.g. "run-wasm /bin/snake-wasm.wasm step 20") */
  g_wasm_nargs = wr->nargs;
  for (unsigned i = 0; i < wr->nargs; i++) {
    memcpy(g_wasm_args[i], wr->args[i].data(), wr->args[i].size());
    g_wasm_arglen[i] = (uint32_t)wr->args[i].size();
  }
  /* the preopen fd 3's directory handle on the VFS root (for fd-readdir /
   * fd-filestat-get on fd 3) */
  if (vfs_open(moosk::strref{"/", 1}, VFS_O_RDONLY | VFS_O_DIRECTORY,
               &g_wasm_preopen) == 0)
    g_wasm_preopen_open = true;
#if !defined(__aarch64__) && !defined(__riscv)
  if (wr->use_jit) {
    sh_printf(con, "run-wasm: no jit backend in this build\n");
    goto out;
  }
#endif
  /* resolve against this task's inherited cwd; task_path lazily allocates
   * the per-task fs ctx, which task_die now destroys on every exit path
   * (sys_task_ctx_destroy), so no leak */
  abslen = task_path(abs, wr->path.ref());
  if (abslen < 0) {
    sh_printf(con, "run-wasm: bad path\n");
    goto out;
  }
  absref = abs.ref();
  if (vfs_open(absref, VFS_O_RDONLY, &f)) {
    sh_printf(con, "run-wasm: cannot open '%v'\n", absref.arg());
    goto out;
  }
  f_open = 1;
  /* largest module we load into kernel memory in one go */
  static constexpr uint64_t WASM_MAX_MODULE_SIZE = 16u << 20;
  if (vfs_fstat(&f, &st) || st.size == 0 || st.size > WASM_MAX_MODULE_SIZE) {
    sh_printf(con, "run-wasm: bad file size\n");
    goto out;
  }
  buf = (uint8_t *)malloc((size_t)st.size);
  if (!buf) {
    sh_printf(con, "run-wasm: out of memory\n");
    goto out;
  }
  /* 9p caps reads at its chunk size; read in cfg::fs_p9_chunk pieces */
  while (total < st.size) {
    size_t want = st.size - total;
    long r;

    if (want > cfg::fs_p9_chunk)
      want = cfg::fs_p9_chunk;
    r = vfs_read(&f, buf + total, want, off + total);
    if (r <= 0)
      break;
    total += (size_t)r;
  }
  if (total != st.size) {
    sh_printf(con, "run-wasm: short read\n");
    goto out;
  }

  ctx = moos_wasm_ctx_create(&k_wasm_ops);
  moos_wasm_ctx_set_backend(ctx, wr->use_jit ? 1 : 0);
  m = moos_wasm_module_load(ctx, buf, total);
  if (!m) {
    sh_printf(con, "run-wasm: malformed: %v\n", wasm_err(ctx).arg());
    goto out;
  }
  /* GUEST CODE from here (instantiate may run the module start
   * function, invoke runs _start): the BKL is released for the whole
   * guest run so the other harts can make progress. The host-call
   * surface reachable from the guest uses its own locks (console tx
   * sleep_lock, buddy/mm locks), never bare BKL assumptions. */
  bkl_guest_begin();
  in = moos_wasm_instantiate(ctx, m);
  if (in) {
    int r = moos_wasm_invoke(ctx, in, (const uint8_t *)"_start",
                             sizeof("_start") - 1, NULL, 0, NULL, 0);

    if (r > 0)
      sh_printf(con, "run-wasm: exited (%d)\n", r);
    else if (r == 0)
      sh_printf(con, "run-wasm: _start returned\n");
    else
      sh_printf(con, "run-wasm: %v\n", wasm_err(ctx).arg());
    if (r >= 0)
      rc = 0;
  } else {
    sh_printf(con, "run-wasm: instantiate failed: %v\n", wasm_err(ctx).arg());
  }
  bkl_guest_end();

out:
  /* the guest may have exited (proc_exit) with files/sockets still open */
  for (unsigned i = 0; i < WASM_MAX_FILE_FDS; i++)
    if (g_wasm_fds[i].used) {
      vfs_close(&g_wasm_fds[i].f);
      g_wasm_fds[i].used = false;
    }
#if MOOSK_CFG_DRIVERS_NET
  for (unsigned i = 0; i < WASM_MAX_SOCKET_FDS; i++)
    if (g_wasm_socks[i].used && g_wasm_socks[i].handle >= 0)
      net::net_tcp_close(g_wasm_socks[i].handle);
#endif
  if (g_wasm_preopen_open) {
    vfs_close(&g_wasm_preopen);
    g_wasm_preopen_open = false;
  }
  if (f_open)
    vfs_close(&f);
  if (in)
    moos_wasm_instance_free(in);
  if (m)
    moos_wasm_module_free(m);
  if (ctx)
    moos_wasm_ctx_destroy(ctx);
  free(buf);
  wr->rc = rc;
}

} // namespace
SHELL_CMD("run-wasm", "run a wasm module as its own kernel task",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (argc < 2) {
              sh_printf(con, "usage: run-wasm <path.wasm> [--jit] [args...]\n");
              return 1;
            }
            struct wasm_run *wr = new wasm_run();
            if (!wr) {
              sh_printf(con, "run-wasm: out of memory\n");
              return 1;
            }
            wr->path = argv[1];
            for (int i = 1; i < argc && wr->nargs < WASM_MAX_ARGS; i++) {
              if (argv[i] == "--jit") {
                wr->use_jit = true;
                continue;
              }
              if (argv[i].size() >= WASM_MAX_ARG_LEN) {
                sh_printf(con, "run-wasm: argument too long '%v'\n",
                          argv[i].arg());
                delete wr;
                return 1;
              }
              wr->args[wr->nargs++] = argv[i];
            }
            /* the guest runs in its own plain task; the shell waits for it
             * (foreground), so output ordering is unchanged */
            struct task *t = task_create_held(
                "wasm", [wr](struct task *) { wasm_run_task(wr); });
            if (!t) {
              sh_printf(con, "run-wasm: out of memory\n");
              delete wr;
              return 1;
            }
            sched_wait_task(t);
            int rc = wr->rc;
            delete wr;
            return rc;
          });
} /* namespace moos */
