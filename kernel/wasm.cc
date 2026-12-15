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

/* ---- engine ops table (MoosWASMOps) ---- */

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
#define WASM_MAX_ARGS 9
#define WASM_MAX_ARG_LEN 128
static moos::sleep_lock g_wasm_args_lock("run-wasm args");
static char g_wasm_args[WASM_MAX_ARGS][WASM_MAX_ARG_LEN] MOOSK_GUARDED_BY(
    g_wasm_args_lock);
/* the guest ABI is (ptr, len), so the stored args are not NUL-terminated */
static uint32_t g_wasm_arglen[WASM_MAX_ARGS] MOOSK_GUARDED_BY(g_wasm_args_lock);
static uint32_t g_wasm_nargs MOOSK_GUARDED_BY(g_wasm_args_lock);

/* WASI preview2 file fds: 0-2 = console stdio, 3 = preopen dir (the VFS
 * root "/"), 4.. = files opened via path-open. The table is per-invocation:
 * cmd_run_wasm holds g_wasm_args_lock across the whole guest run and closes
 * any slots the guest left open on the way out. */
#define WASM_PREOPEN_FD 3u
#define WASM_FIRST_FILE_FD 4u
#define WASM_MAX_FILE_FDS 8
struct wasm_file_fd {
  struct vfs_file f;
  uint64_t off;
  bool used;
};
static struct wasm_file_fd
    g_wasm_fds[WASM_MAX_FILE_FDS] MOOSK_GUARDED_BY(g_wasm_args_lock);

/* wasip2 oflags / rights bits (only the ones the VFS can honor) */
#define WASI2_OFLAG_CREAT 1u
#define WASI2_OFLAG_DIRECTORY 2u
#define WASI2_OFLAG_EXCL 4u
#define WASI2_OFLAG_TRUNC 8u
#define WASI2_RIGHT_FD_READ (1ull << 1)
#define WASI2_RIGHT_FD_WRITE (1ull << 6)

/* map a VFS error (negative MOOSK_E*) to a WASI errno */
static uint32_t wasi_err_from_vfs(int e) {
  if (e == 0)
    return 0;
  switch (e) {
  case MOOSK_ENOENT:
    return 44; /* ENOENT */
  case MOOSK_EACCES:
  case MOOSK_EPERM:
    return 2; /* EACCES */
  case MOOSK_EISDIR:
    return 31; /* EISDIR */
  case MOOSK_EBADF:
    return 8; /* EBADF */
  case MOOSK_EEXIST:
    return 20; /* EEXIST */
  case MOOSK_EINVAL:
    return 28; /* EINVAL */
  case MOOSK_ENOSYS:
    return 52; /* ENOSYS */
  default:
    return 29; /* EIO */
  }
}

/* ---- WASI preview1 + preview2 ops (one shared backend) ---- */

uint32_t k_wasi_write(uint32_t fd, const uint8_t *buf, size_t len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  if (fd >= WASM_FIRST_FILE_FD) {
    if (fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
      return 8; /* EBADF */
    struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
    if (!s->used)
      return 8;
    long r = vfs_write(&s->f, buf, len, s->off);
    if (r < 0)
      return 29; /* EIO */
    s->off += (uint64_t)r;
    return 0;
  }
  struct console *c = sched_con();
  if (!c || fd > 2)
    return 8; /* EBADF */
  {           /* whole buffer: a print region, see console.hh */
    moosk::guard<sleep_lock> g(&c->tx);
    for (size_t i = 0; i < len; i++)
      con_putc(c, (char)buf[i]);
  }
  return 0;
}

int64_t k_wasi_read(uint32_t fd, uint8_t *buf, size_t len)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  if (fd >= WASM_FIRST_FILE_FD) {
    if (fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
      return -8; /* -EBADF */
    struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
    if (!s->used)
      return -8;
    long r = vfs_read(&s->f, buf, len, s->off);
    if (r < 0)
      return -29; /* -EIO */
    s->off += (uint64_t)r;
    return (int64_t)r;
  }
  struct console *c = sched_con();
  if (!c || fd > 0)
    return -8; /* -EBADF */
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
  if (fd < WASM_FIRST_FILE_FD)
    return 0;
  if (fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
    return 8; /* EBADF */
  struct wasm_file_fd *s = &g_wasm_fds[fd - WASM_FIRST_FILE_FD];
  if (!s->used)
    return 8;
  int r = vfs_close(&s->f);
  s->used = false;
  return wasi_err_from_vfs(r);
}

uint32_t k_wasi_seek(uint32_t fd, int64_t offset, uint8_t whence,
                     uint64_t *new_offset) MOOSK_REQUIRES(&g_wasm_args_lock) {
  if (fd < WASM_FIRST_FILE_FD)
    return 52; /* NOSYS: the console is not seekable */
  if (fd >= WASM_FIRST_FILE_FD + WASM_MAX_FILE_FDS)
    return 8; /* EBADF */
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
      return 29; /* EIO */
    base = st.size;
    break;
  }
  default:
    return 28; /* EINVAL */
  }
  int64_t newoff = (int64_t)base + offset;
  if (newoff < 0)
    return 28; /* EINVAL */
  s->off = (uint64_t)newoff;
  *new_offset = s->off;
  return 0;
}

/* preview2 path-open: `dir_fd` must be the preopen (fd 3 = "/"); the path is
 * resolved against the root. EXCL/TRUNC are not supported by the VFS. */
uint32_t k_wasi_path_open(uint32_t dir_fd, const uint8_t *path, size_t path_len,
                          uint32_t oflags, uint64_t rights_base,
                          uint32_t fdflags, uint32_t *out_fd)
    MOOSK_REQUIRES(&g_wasm_args_lock) {
  (void)fdflags;
  if (dir_fd != WASM_PREOPEN_FD)
    return 8; /* EBADF */
  if (oflags & (WASI2_OFLAG_EXCL | WASI2_OFLAG_TRUNC))
    return 52; /* NOSYS */
  uint32_t flags = VFS_O_RDONLY;
  if ((rights_base & WASI2_RIGHT_FD_READ) &&
      (rights_base & WASI2_RIGHT_FD_WRITE))
    flags = VFS_O_RDWR;
  else if (rights_base & WASI2_RIGHT_FD_WRITE)
    flags = VFS_O_WRONLY;
  if (oflags & WASI2_OFLAG_CREAT)
    flags |= VFS_O_CREAT;
  if (oflags & WASI2_OFLAG_DIRECTORY)
    flags |= VFS_O_DIRECTORY;
  int slot = -1;
  for (int i = 0; i < WASM_MAX_FILE_FDS; i++)
    if (!g_wasm_fds[i].used) {
      slot = i;
      break;
    }
  if (slot < 0)
    return 51; /* ENOSPC: fd table full (pragmatic cap) */
  moosk::string abs;
  moosk::strref pathref{(const char *)path, (unsigned)path_len};
  if (vfs_path_join(abs, moosk::strref{"/", 1}, pathref) < 0)
    return 28; /* EINVAL */
  struct vfs_file f;
  int r = vfs_open(abs.ref(), flags, &f);
  if (r)
    return wasi_err_from_vfs(r);
  g_wasm_fds[slot].f = f;
  g_wasm_fds[slot].off = 0;
  g_wasm_fds[slot].used = true;
  *out_fd = WASM_FIRST_FILE_FD + (uint32_t)slot;
  return 0;
}

uint64_t k_wasi_now_nanos(uint32_t) { return time_uptime_ms() * 1000000ull; }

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
    return 29; /* EIO */
  if (len != f.stride * f.height)
    return 22; /* EINVAL */
  memcpy(f.base, src, len);
  return moos::fb_flush() == 0 ? 0 : 29;
#else
  (void)src;
  (void)len;
  return 52; /* ENOSYS */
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
        },
    .moos =
        {
            .version = MOOS_OPS_VERSION,
            .fb_size = k_moos_fb_size,
            .fb_dims = k_moos_fb_dims,
            .fb_flush = k_moos_fb_flush,
        },
};

/* ---- the command ----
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
  moosk::string path;                 /* argv[1]: the module file to load */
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
#if !defined(__aarch64__) && !defined(__riscv)
  if (wr->use_jit) {
    sh_printf(con, "run-wasm: no jit backend in this build\n");
    goto out;
  }
#endif
  /* resolve against this task's inherited cwd (sched_init_cwd) directly:
   * task_path would lazily allocate a per-task fs ctx, and a kernel task
   * that dies via task_die has no exit path that frees it (only the
   * syscall exit frees ctx) — that would leak one task_fs per run */
  abslen = vfs_path_join(abs, sched_init_cwd(), wr->path.ref());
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
  if (vfs_fstat(&f, &st) || st.size == 0 || st.size > (16u << 20)) {
    sh_printf(con, "run-wasm: bad file size\n");
    goto out;
  }
  buf = (uint8_t *)malloc((size_t)st.size);
  if (!buf) {
    sh_printf(con, "run-wasm: out of memory\n");
    goto out;
  }
  /* 9p caps reads at P9_CHUNK; read in 1 KiB pieces */
  while (total < st.size) {
    size_t want = st.size - total;
    long r;

    if (want > 1024)
      want = 1024;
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
  /* the guest may have exited (proc_exit) with files still open */
  for (int i = 0; i < WASM_MAX_FILE_FDS; i++)
    if (g_wasm_fds[i].used) {
      vfs_close(&g_wasm_fds[i].f);
      g_wasm_fds[i].used = false;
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
            struct task *t =
                task_create_held("wasm", [wr](struct task *) { wasm_run_task(wr); });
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
