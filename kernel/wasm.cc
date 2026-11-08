/* kernel/wasm.c — run-wasm: load a wasm module from the VFS and run it
 * in KERNEL space through the shared wasm runtime (wasm/). The module
 * is fully validated before instantiation and every guest memory
 * access is bounds-checked at runtime; traps kill the guest, not the
 * kernel. Float-typed modules are rejected by the validator in this
 * build (MOOSK_WASM_NOFP) — TODO(fp): enable hardware fp kernel-wide
 * (rv64 mstatus.FS, arm64 -mgeneral-regs-only off, x86_64 CR4.OSFXSR
 * + fp save/restore in task_switch) and drop the define; see
 * wasm/interp.c.
 */
#include "wasm.hh"

#include "console.hh"
#include "drivers/virtio/vrng.hh"
#include "hal.hh"
#include "mm.hh"
#include "moosk/alloc.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "syscall.hh"
#include "time.hh"
#include "vfs.hh"
namespace moos {


/* --------------------------------------------------------- kernel glue */

static void *wa_alloc(void *ctx, size_t n) {
  (void)ctx;
  return malloc(n);
}
static void wa_free(void *ctx, void *p) {
  (void)ctx;
  free(p);
}
static void *wa_calloc(void *ctx, size_t n, size_t m) {
  (void)ctx;
  return calloc(n, m);
}
static wasm::wasm_alloc wasm_kalloc = {
    .alloc = wa_alloc, .free = wa_free, .calloc = wa_calloc, .ctx = NULL};

/* jit exec-page hook (W^X): code is copied into a dedicated 2 MiB
 * contiguous block while it is still RW, then the kernel 1:1 leaf is
 * flipped to R|X (never W|X). jit_unpublish flips it back and frees. */
namespace wasm {
void *jit_publish(const void *code, size_t len) {
  if (len > (2UL << 20))
    return NULL; /* exec pool granularity: one 2 MiB block */
  const size_t block = 2UL << 20;
  const size_t npages = block >> hal::page_shift;
  /* contig alloc is not 2 MiB-aligned: over-allocate, align, free edges */
  char *raw = (char *)mm_pages_alloc_contig(npages + 1);
  if (!raw)
    return NULL;
  uintptr_t p = ((uintptr_t)raw + block - 1) & ~(block - 1);
  for (char *q = raw; q < (char *)p; q += hal::page_size)
    mm_page_free(q);
  for (char *q = (char *)p + block; q < raw + (npages + 1) * hal::page_size;
       q += hal::page_size)
    mm_page_free(q);
  memcpy((void *)p, code, len);
  if (hal::mmu_kprotect(p, block, MMU_PROT_R | MMU_PROT_X)) {
    for (size_t i = 0; i < npages; i++)
      mm_page_free((char *)p + (i << hal::page_shift));
    return NULL;
  }
#if defined(__riscv)
  __asm__ volatile("fence.i" ::: "memory");
#elif defined(__aarch64__)
  __asm__ volatile("ic iallu\ndsb ish\nisb" ::: "memory");
#endif
  return (void *)p;
}
void jit_unpublish(void *exec, size_t len) {
  (void)len;
  uintptr_t pa = (uintptr_t)exec;
  hal::mmu_kprotect(pa, 2UL << 20, MMU_PROT_R | MMU_PROT_W);
  for (size_t i = 0; i < (2UL << 20 >> hal::page_shift); i++)
    mm_page_free((char *)pa + (i << hal::page_shift));
}
} // namespace wasm

/* ------------------------------------------------- wasi preview1 backend */

static uint32_t k_write(void *ctx, uint32_t fd, const uint8_t *buf,
                        uint32_t len) {
  struct console *c = sched_con();
  (void)ctx;
  if (!c || fd > 2)
    return 8; /* wasi EBADF */
  con_tx_lock(c); /* whole buffer: a print region, see console.hh */
  for (uint32_t i = 0; i < len; i++)
    con_putc(c, (char)buf[i]);
  con_tx_unlock(c);
  return 0;
}

static uint32_t k_read(void *ctx, uint32_t fd, uint8_t *buf, uint32_t len) {
  struct console *c = sched_con();
  (void)ctx;
  if (!c || fd > 0)
    return 8; /* wasi EBADF */
  for (uint32_t i = 0; i < len; i++) {
    int ch = con_getc(c);
    if (ch < 0)
      return (uint32_t)i;
    buf[i] = (uint8_t)ch;
  }
  return len;
}

static uint32_t k_close(void *ctx, uint32_t fd) {
  (void)ctx;
  (void)fd;
  return 0;
}

static void k_exit(void *ctx, uint32_t code) {
  /* the engine records stop/exit_code; nothing else to do here */
  (void)ctx;
  (void)code;
}

static uint64_t k_clock(void *ctx, uint32_t id) {
  (void)ctx;
  (void)id; /* REALTIME vs MONOTONIC: both report uptime ns for now */
  return time_uptime_ms() * 1000000ull;
}

static void k_random(void *ctx, uint8_t *buf, uint32_t len) {
  (void)ctx;
#if MOOSK_CFG_DRIVERS_VRNG
  if (hal::virtio_rng::vrng_available()) {
    hal::virtio_rng::vrng_read(buf, len);
    return;
  }
#endif
  /* HACK: fixed-seed xorshift fallback when no virtio-rng device is present */
  static uint32_t seed = 0x9e3779b9u;
  for (uint32_t i = 0; i < len; i++) {
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    buf[i] = (uint8_t)seed;
  }
}

static wasm::wasi_backend wasm_kbe = {.ctx = NULL,
                                .write = k_write,
                                .read = k_read,
                                .close = k_close,
                                .exit = k_exit,
                                .clock = k_clock,
                                .random = k_random,
                                .args = NULL,
                                .nargs = 0,
                                .envs = NULL,
                                .nenvs = 0};

/* non-WASI imports: trap at runtime (all p1 fns we care about come from
 * wasi_p1_install; anything else the module wants is not provided) */
static void hf_unsupported(void *ctx, wasm::wctx *t, const wasm::wasm_val *params,
                           uint32_t nparams, wasm::wasm_val *results,
                           uint32_t nresults) {
  (void)ctx;
  (void)params;
  (void)nparams;
  (void)results;
  (void)nresults;
  t->trap = wasm::WTRAP_INTERNAL;
}

/* ------------------------------------------------------------ the command */

static int cmd_run_wasm(struct console *con, int argc, const char *const *argv) {
  char abs[VFS_PATH];
  char err[256] = {0};
  struct vfs_file f;
  struct vfs_stat st;
  wasm::wasm_module *m = NULL;
  wasm::wasm_instance *in = NULL;
  wasm::wasm_hostfn *fns = NULL;
  void **ctxs = NULL;
  uint8_t *buf = NULL;
  uint64_t off = 0;
  size_t total = 0;
  int f_open = 0;
  int rc = 1;
  int use_jit = 0;

  if (argc < 2) {
    sh_printf(con, "usage: run-wasm <path.wasm> [--jit]\n");
    return 1;
  }
  for (int i = 2; i < argc; i++) {
    if (strcmp(argv[i], "--jit") == 0)
      use_jit = 1;
    else {
      sh_printf(con, "run-wasm: unknown option '%s'\n", argv[i]);
      return 1;
    }
  }
  if (use_jit && !wasm::wasm_jit_available()) {
    sh_printf(con, "run-wasm: no jit backend in this build\n");
    return 1;
  }
  if (task_path(abs, sizeof(abs), argv[1])) {
    sh_printf(con, "run-wasm: bad path\n");
    return 1;
  }
  if (vfs_open(abs, VFS_O_RDONLY, &f)) {
    sh_printf(con, "run-wasm: cannot open '%s'\n", abs);
    return 1;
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

  m = wasm::wasm_module_decode(buf, total, &wasm_kalloc, err, sizeof(err));
  if (!m) {
    sh_printf(con, "run-wasm: malformed: %s\n", err);
    goto out;
  }
  if (wasm::wasm_module_validate(m, err, sizeof(err))) {
    sh_printf(con, "run-wasm: invalid: %s\n", err);
    goto out;
  }
  fns = (wasm::wasm_hostfn *)calloc(m->nimp_funcs ? m->nimp_funcs : 1, sizeof(wasm::wasm_hostfn));
  ctxs = (void **)calloc(m->nimp_funcs ? m->nimp_funcs : 1, sizeof(void *));
  if (!fns || !ctxs) {
    sh_printf(con, "run-wasm: out of memory\n");
    goto out;
  }
  {
    wasm::wasm_host_imports hi = {fns, ctxs, NULL, 0};

    wasi_p1_install(m, &hi, &wasm_kbe);
    for (uint32_t i = 0; i < m->nimp_funcs; i++)
      if (!fns[i])
        fns[i] = hf_unsupported;

    /* kernel-side guest resource limits. jit mode nests native
     * frames (~250 bytes/call) on the 16 KiB task stack, so the
     * call depth is much lower than the interpreter's tail-call
     * chain; deeper guest recursion traps "call stack exhausted" */
    wasm::wasm_limits lim = {256u, /* 16 MiB */
                       128u * 1024,
                       use_jit ? 32u : 512u};
    in = wasm::wasm_instance_new_backend(m, &hi, &lim, &wasm_kalloc,
                                   use_jit ? "jit" : NULL, err, sizeof(err));
  }
  if (!in) {
    sh_printf(con, "run-wasm: instantiate failed: %s\n", err);
    goto out;
  }

  {
    wasm::wasm_val results[16];
    int r =
        wasm::wasm_instance_run(in, "_start", NULL, 0, results, 0, err, sizeof(err));
    int stopped = 0;
    uint32_t code = wasm::wasm_instance_exit_code(in, &stopped);

    if (r == 0 && stopped)
      sh_printf(con, "run-wasm: exited (%u)\n", code);
    else if (r == 0)
      sh_printf(con, "run-wasm: _start returned\n");
    else {
      sh_printf(con, "run-wasm: trap: %s\n", err);
      rc = 1;
      goto out;
    }
    rc = 0;
  }

out:
  if (f_open)
    vfs_close(&f);
  if (in)
    wasm::wasm_instance_free(in);
  if (m)
    wasm::wasm_module_free(m);
  free(fns);
  free(ctxs);
  free(buf);
  return rc;
}
SHELL_CMD("run-wasm", "run a wasm module in kernel space", cmd_run_wasm);
} /* namespace moos */
