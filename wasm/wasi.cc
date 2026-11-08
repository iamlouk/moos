/* wasi_snapshot_preview1 hostcall layer.
 * Maps preview1 imports onto a small backend callback set so the same
 * code serves the host tool (POSIX) and, later, moosk (console/VFS).
 * All guest pointers are bounds-checked through wasm_mem_ptr.
 */
#include "wasm.hh"

namespace moos {
namespace wasm {

#define P1_MOD "wasi_snapshot_preview1"

/* preview1 errno values (subset we emit) */
enum {
  WP1_SUCCESS = 0,
  WP1_FAULT = 21,
  WP1_INVAL = 28,
  WP1_NOSYS = 52,
};

struct wctx;

static uint32_t rd_u32(wasm_instance *in, uint32_t addr) {
  uint8_t *p = (uint8_t *)wasm_mem_ptr(in, addr, 4);
  if (!p)
    return 0;
  return (uint32_t)p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 |
         (uint32_t)p[3] << 24;
}
static int wr_u32(wasm_instance *in, uint32_t addr, uint32_t v) {
  uint8_t *p = (uint8_t *)wasm_mem_ptr(in, addr, 4);
  if (!p)
    return -1;
  p[0] = (uint8_t)v;
  p[1] = (uint8_t)(v >> 8);
  p[2] = (uint8_t)(v >> 16);
  p[3] = (uint8_t)(v >> 24);
  return 0;
}
static int wr_u64(wasm_instance *in, uint32_t addr, uint64_t v) {
  uint8_t *p = (uint8_t *)wasm_mem_ptr(in, addr, 8);
  if (!p)
    return -1;
  for (int i = 0; i < 8; i++)
    p[i] = (uint8_t)(v >> (8 * i));
  return 0;
}

static void ret_errno(wasm_val *r, uint32_t e) {
  r->type = WT_I32;
  r->u.i32 = (int32_t)e;
}

/* ------------------------------------------------------------- hostcalls */

static void hf_proc_exit(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                         wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  (void)p;
  (void)np;
  (void)r;
  (void)nr;
  t->stop = 1;
  t->exit_code = p[0].u.i32;
  if (be && be->exit)
    be->exit(be->ctx, p[0].u.i32);
}

static void hf_fd_write(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                        wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  wasm_instance *in = t->inst;
  uint32_t fd = p[0].u.i32, iovs = p[1].u.i32, niov = p[2].u.i32;
  uint32_t outp = p[3].u.i32;
  uint64_t total = 0;
  (void)np;
  (void)nr;

  for (uint32_t i = 0; i < niov; i++) {
    uint32_t base = rd_u32(in, iovs + i * 8);
    uint32_t len = rd_u32(in, iovs + i * 8 + 4);
    uint8_t *buf = (uint8_t *)wasm_mem_ptr(in, base, len ? len : 1);
    if (len && !buf) {
      ret_errno(r, WP1_FAULT);
      return;
    }
    if (len) {
      uint32_t e = be->write(be->ctx, fd, buf, len);
      if (e) {
        ret_errno(r, e);
        return;
      }
      total += len;
    }
  }
  if (wr_u32(in, outp, (uint32_t)total)) {
    ret_errno(r, WP1_FAULT);
    return;
  }
  ret_errno(r, WP1_SUCCESS);
}

static void hf_fd_read(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                       wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  wasm_instance *in = t->inst;
  uint32_t fd = p[0].u.i32, iovs = p[1].u.i32, niov = p[2].u.i32;
  uint32_t outp = p[3].u.i32;
  uint64_t total = 0;
  (void)np;
  (void)nr;

  for (uint32_t i = 0; i < niov; i++) {
    uint32_t base = rd_u32(in, iovs + i * 8);
    uint32_t len = rd_u32(in, iovs + i * 8 + 4);
    uint8_t *buf = (uint8_t *)wasm_mem_ptr(in, base, len ? len : 1);
    if (len && !buf) {
      ret_errno(r, WP1_FAULT);
      return;
    }
    if (len) {
      uint32_t e = be->read(be->ctx, fd, buf, len);
      if (e) {
        ret_errno(r, e);
        return;
      }
      total += len;
    }
  }
  if (wr_u32(in, outp, (uint32_t)total)) {
    ret_errno(r, WP1_FAULT);
    return;
  }
  ret_errno(r, WP1_SUCCESS);
}

static void hf_fd_close(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                        wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  (void)t;
  (void)np;
  (void)nr;
  ret_errno(r, be->close(be->ctx, (uint32_t)p[0].u.i32));
}

static void hf_fd_seek(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                       wasm_val *r, uint32_t nr) {
  (void)ctx;
  (void)t;
  (void)p;
  (void)np;
  (void)nr;
  ret_errno(r, WP1_NOSYS);
}

static void hf_clock_time_get(void *ctx, wctx *t, const wasm_val *p,
                              uint32_t np, wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  wasm_instance *in = t->inst;
  uint32_t outp = p[2].u.i32;
  (void)np;
  (void)nr;
  if (wr_u64(in, outp, be->clock(be->ctx, (uint32_t)p[0].u.i32))) {
    ret_errno(r, WP1_FAULT);
    return;
  }
  ret_errno(r, WP1_SUCCESS);
}

static void hf_random_get(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                          wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  wasm_instance *in = t->inst;
  uint32_t buf = p[0].u.i32, len = p[1].u.i32;
  uint8_t *ptr = (uint8_t *)wasm_mem_ptr(in, buf, len ? len : 1);
  (void)np;
  (void)nr;
  if (len && !ptr) {
    ret_errno(r, WP1_FAULT);
    return;
  }
  if (len)
    be->random(be->ctx, ptr, len);
  ret_errno(r, WP1_SUCCESS);
}

static void hf_args_sizes_get(void *ctx, wctx *t, const wasm_val *p,
                              uint32_t np, wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  wasm_instance *in = t->inst;
  uint32_t argc = be->nargs, bytes = 0;
  (void)np;
  (void)nr;
  for (uint32_t i = 0; i < argc; i++)
    bytes += strlen(be->args[i]) + 1;
  if (wr_u32(in, p[0].u.i32, argc) || wr_u32(in, p[1].u.i32, bytes)) {
    ret_errno(r, WP1_FAULT);
    return;
  }
  ret_errno(r, WP1_SUCCESS);
}

static void hf_args_get(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                        wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  wasm_instance *in = t->inst;
  uint32_t argv = p[0].u.i32, bufp = p[1].u.i32;
  (void)np;
  (void)nr;
  for (uint32_t i = 0; i < be->nargs; i++) {
    size_t len = strlen(be->args[i]);
    uint8_t *dst = (uint8_t *)wasm_mem_ptr(in, bufp, len + 1);
    if (!dst || wr_u32(in, argv + i * 4, bufp)) {
      ret_errno(r, WP1_FAULT);
      return;
    }
    memcpy(dst, be->args[i], len);
    dst[len] = 0;
    bufp += (uint32_t)len + 1;
  }
  ret_errno(r, WP1_SUCCESS);
}

static void hf_environ_sizes_get(void *ctx, wctx *t, const wasm_val *p,
                                 uint32_t np, wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  wasm_instance *in = t->inst;
  uint32_t n = be->nenvs, bytes = 0;
  (void)np;
  (void)nr;
  for (uint32_t i = 0; i < n; i++)
    bytes += strlen(be->envs[i]) + 1;
  if (wr_u32(in, p[0].u.i32, n) || wr_u32(in, p[1].u.i32, bytes)) {
    ret_errno(r, WP1_FAULT);
    return;
  }
  ret_errno(r, WP1_SUCCESS);
}

static void hf_environ_get(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                           wasm_val *r, uint32_t nr) {
  const wasi_backend *be = (const wasi_backend *)ctx;
  wasm_instance *in = t->inst;
  uint32_t envp = p[0].u.i32, bufp = p[1].u.i32;
  (void)np;
  (void)nr;
  for (uint32_t i = 0; i < be->nenvs; i++) {
    size_t len = strlen(be->envs[i]);
    uint8_t *dst = (uint8_t *)wasm_mem_ptr(in, bufp, len + 1);
    if (!dst || wr_u32(in, envp + i * 4, bufp)) {
      ret_errno(r, WP1_FAULT);
      return;
    }
    memcpy(dst, be->envs[i], len);
    dst[len] = 0;
    bufp += (uint32_t)len + 1;
  }
  ret_errno(r, WP1_SUCCESS);
}

static void hf_enosys(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                      wasm_val *r, uint32_t nr) {
  (void)ctx;
  (void)t;
  (void)p;
  (void)np;
  (void)nr;
  ret_errno(r, WP1_NOSYS);
}

/* ------------------------------------------------------------ installer */

int wasi_p1_install(const wasm_module *m, wasm_host_imports *hi,
                    const wasi_backend *be) {
  static const struct {
    const char *name;
    wasm_hostfn fn;
  } tab[] = {
      {"proc_exit", hf_proc_exit},
      {"fd_write", hf_fd_write},
      {"fd_read", hf_fd_read},
      {"fd_close", hf_fd_close},
      {"fd_seek", hf_fd_seek},
      {"clock_time_get", hf_clock_time_get},
      {"random_get", hf_random_get},
      {"args_get", hf_args_get},
      {"args_sizes_get", hf_args_sizes_get},
      {"environ_get", hf_environ_get},
      {"environ_sizes_get", hf_environ_sizes_get},
  };
  /* fns[]/ctxs[] are indexed by FUNC-IMPORT index (the engine's hosts[]
   * is), so k advances on EVERY func import — counting only wasi imports
   * here would shift handlers when the module imports a non-wasi func
   * first (silent misdispatch) */
  uint32_t k = 0;
  for (uint32_t i = 0; i < m->nimports; i++) {
    const wimport *im = &m->imports[i];
    if (im->kind != WK_FUNC)
      continue;
    if (im->mod.len == sizeof(P1_MOD) - 1 &&
        memcmp(im->mod.ptr, P1_MOD, sizeof(P1_MOD) - 1) == 0) {
      wasm_hostfn fn = hf_enosys;
      for (size_t j = 0; j < sizeof(tab) / sizeof(tab[0]); j++) {
        if (im->field.len == strlen(tab[j].name) &&
            memcmp(im->field.ptr, tab[j].name, im->field.len) == 0) {
          fn = tab[j].fn;
          break;
        }
      }
      hi->fns[k] = fn;
      hi->ctxs[k] = (void *)be;
    }
    k++;
  }
  return 0;
}

} // namespace wasm
} // namespace moos
