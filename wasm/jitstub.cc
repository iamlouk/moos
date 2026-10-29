/* jitstub — linked when the build has no JIT backend for the host
 * architecture (moosk kernel builds today, non-supported hosts). The
 * API surface matches wasm/jit.c; selecting backend "jit" through
 * wasm_instance_new_backend fails cleanly with "no jit backend". */
#include "wasm.hh"

namespace moos {
namespace wasm {

int wasm_jit_available(void) { return 0; }

static void stub_err(char *err, size_t errsz, const char *msg) {
  size_t i = 0;
  if (!err || !errsz)
    return;
  while (msg[i] && i + 1 < errsz) {
    err[i] = msg[i];
    i++;
  }
  err[i] = 0;
}

int wasm_jit_compile_all(wasm_instance *in, char *err, size_t errsz) {
  (void)in;
  stub_err(err, errsz, "no jit backend on this host");
  return -1;
}

void wasm_jit_free(wasm_instance *in) { (void)in; }

void wj_run(wctx *t, const wcallobj *cb) {
  /* unreachable: jit cbs are never created without a backend */
  (void)cb;
  t->trap = WTRAP_INTERNAL;
}

} // namespace wasm
} // namespace moos
