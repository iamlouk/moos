/* test-moosk-wasm — host-side tool for the moos wasm runtime.
 *
 * Subcommands:
 *   validate FILE           decode + full spec validation (one-shot)
 *   dump FILE               module summary + compiled slot IR
 *   run FILE [--func F]     instantiate + run an exported function
 *   serve                   resident line protocol on stdin/stdout — the
 *                           ONLY stateful mode; the python oracle
 *                           (test/wasm/runwast.py) drives it. The tool
 *                           never sees JSON; the tool never judges
 *                           pass/fail — it reports raw outcomes.
 *
 * Serve protocol (one request per line, one response per line):
 *   load ID FILE          -> ok | err REASON...
 *                           (decode + validate + instantiate; keeps the
 *                           instance resident under ID; covers
 *                           assert_uninstantiable via the err path)
 *   invoke ID FIELD ARGS  -> ok RESULTS | trap NAME | exit CODE
 *                           | err REASON...
 *                           ARGS/RESULTS = "-" / "i32:5,f64:1" lists and
 *                           "i32:-5 f32:2147483648" words; i32 decimal
 *                           signed, i64/f32/f64 raw bit patterns unsigned
 *                           decimal (wast2json conventions), refs as
 *                           "null"/"nonnull"
 *   validate FILE         -> ok | bad REASON...
 *                           (covers assert_invalid/assert_malformed)
 *   free ID               -> ok | err no-instance
 *   # comment, blank lines ignored; EOF ends the session.
 * The instance table holds 64 entries; the oldest is evicted.
 */
#include "wasm.hh"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifdef __APPLE__
#include <pthread.h>
#endif
#include <sys/mman.h>

#include "jit.hh"


namespace moos {
namespace wasm {
/* host exec-page hook for the JIT: copy the emitted code to an
 * executable page (W^X: write under protection toggle, then execute).
 * darwin: MAP_JIT + pthread_jit_write_protect_np; POSIX fallback:
 * RW map, copy, mprotect RX. */
void *jit_publish(const void *code, size_t len) {
  void *p;
#ifdef __APPLE__
  p = mmap(NULL, len, PROT_READ | PROT_WRITE | PROT_EXEC,
           MAP_ANON | MAP_PRIVATE | MAP_JIT, -1, 0);
  if (p == MAP_FAILED)
    return NULL;
  pthread_jit_write_protect_np(0);
  memcpy(p, code, len);
  pthread_jit_write_protect_np(1);
#else
  p = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
  if (p == MAP_FAILED)
    return NULL;
  memcpy(p, code, len);
  if (mprotect(p, len, PROT_READ | PROT_EXEC)) {
    munmap(p, len);
    return NULL;
  }
#endif
  __builtin___clear_cache((char *)p, (char *)p + len);
  return p;
}

void jit_unpublish(void *exec, size_t len) { munmap(exec, len); }

/* backend selection for every instantiation in this process */
static const char *g_backend;

/* ------------------------------------------------------- libc allocator */

static void *la_alloc(void *ctx, size_t n) {
  (void)ctx;
  return malloc(n);
}
static void la_free(void *ctx, void *p) {
  (void)ctx;
  free(p);
}
static void *la_calloc(void *ctx, size_t n, size_t sz) {
  (void)ctx;
  return calloc(n, sz);
}

static wasm_alloc libcal = {
    .alloc = la_alloc, .free = la_free, .calloc = la_calloc, .ctx = NULL};

/* ------------------------------------------------------------ file read */

static uint8_t *read_file(const char *path, size_t *len) {
  FILE *f = fopen(path, "rb");
  uint8_t *buf;
  long sz;
  if (!f)
    return NULL;
  fseek(f, 0, SEEK_END);
  sz = ftell(f);
  fseek(f, 0, SEEK_SET);
  if (sz < 0) {
    fclose(f);
    return NULL;
  }
  buf = (uint8_t *)malloc((size_t)sz ? (size_t)sz : 1);
  if (!buf || (sz && fread(buf, 1, (size_t)sz, f) != (size_t)sz)) {
    free(buf);
    fclose(f);
    return NULL;
  }
  fclose(f);
  *len = (size_t)sz;
  return buf;
}

/* ---------------------------------------------------------- POSIX wasi */

static uint32_t pb_write(void *ctx, uint32_t fd, const uint8_t *buf,
                         uint32_t len) {
  FILE *f = fd == 2 ? stderr : stdout;
  (void)ctx;
  if (fwrite(buf, 1, len, f) != len)
    return 29; /* wasi errno io */
  return 0;
}
static uint32_t pb_read(void *ctx, uint32_t fd, uint8_t *buf, uint32_t len) {
  size_t r = fread(buf, 1, len, fd == 0 ? stdin : stdin);
  (void)ctx;
  return r == len ? 0 : (uint32_t)-1;
}
static uint32_t pb_close(void *ctx, uint32_t fd) {
  (void)ctx;
  (void)fd;
  return 0;
}
static void pb_exit(void *ctx, uint32_t code) {
  (void)ctx;
  (void)code; /* the engine records stop/exit_code */
}
static uint64_t pb_clock(void *ctx, uint32_t id) {
  struct timespec ts;
  (void)ctx;
  clock_gettime(id == 0 ? CLOCK_REALTIME : CLOCK_MONOTONIC, &ts);
  return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}
static void pb_random(void *ctx, uint8_t *buf, uint32_t len) {
  FILE *f;
  (void)ctx;
  f = fopen("/dev/urandom", "rb");
  if (f) {
    size_t r = fread(buf, 1, len, f);
    (void)r;
    fclose(f);
  } else {
    /* HACK: unseeded rand() fallback when /dev/urandom is unavailable */
    for (uint32_t i = 0; i < len; i++)
      buf[i] = (uint8_t)rand();
  }
}

static wasi_backend posix_be(void) {
  wasi_backend be;
  memset(&be, 0, sizeof(be));
  be.write = pb_write;
  be.read = pb_read;
  be.close = pb_close;
  be.exit = pb_exit;
  be.clock = pb_clock;
  be.random = pb_random;
  return be;
}

/* ------------------------------------------------------------ spectest */

/* serve mode shares stdout with the protocol: spectest output goes to
 * stderr so the oracle's framing is never corrupted */
static void st_print(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                     wasm_val *r, uint32_t nr) {
  (void)ctx;
  (void)t;
  (void)r;
  (void)nr;
  fprintf(stderr, "spectest:");
  for (uint32_t i = 0; i < np; i++) {
    switch (p[i].type) {
    case WT_I32:
      fprintf(stderr, " %d", p[i].u.i32);
      break;
    case WT_I64:
      fprintf(stderr, " %lld", (long long)p[i].u.i64);
      break;
    case WT_F32:
      fprintf(stderr, " f32:0x%x", p[i].u.f32_bits);
      break;
    case WT_F64:
      fprintf(stderr, " f64:0x%llx", (unsigned long long)p[i].u.f64_bits);
      break;
    default:
      fprintf(stderr, " ref");
    }
  }
  fprintf(stderr, "\n");
}
static void st_nop(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
                   wasm_val *r, uint32_t nr) {
  (void)ctx;
  (void)t;
  (void)p;
  (void)np;
  (void)r;
  (void)nr;
}

static int name_eq(const wname *n, const char *s) {
  size_t l = strlen(s);
  return n->len == l && memcmp(n->ptr, s, l) == 0;
}

/* spectest host global values (official spec-interpreter defaults) */
enum {
  SPECTEST_GLOBAL_I32 = 666,
  SPECTEST_GLOBAL_I64 = 666,
  SPECTEST_GLOBAL_F32_BITS = 1143383654,          /* 666.6f */
  SPECTEST_GLOBAL_F64_BITS = 4649074691427585229, /* 666.6 */
};

static void host_imports_new(const wasm_module *m, wasm_host_imports *hi) {
  uint32_t nf = m->nimp_funcs ? m->nimp_funcs : 1;
  uint32_t ng = m->nimp_globals ? m->nimp_globals : 1;

  memset(hi, 0, sizeof(*hi));
  /* spectest host memory: 1 page (spec-interpreter default) */
  hi->mem_min_pages = 1;
  hi->fns = (wasm_hostfn *)calloc(nf, sizeof(wasm_hostfn));
  hi->ctxs = (void **)calloc(nf, sizeof(void *));
  hi->gvals = (wasm_val *)calloc(ng, sizeof(wasm_val));
  for (uint32_t i = 0, g = 0; i < m->nimports; i++) {
    const wimport *im = &m->imports[i];
    if (im->kind != WK_GLOBAL)
      continue;
    if (im->mod.len == 8 && memcmp(im->mod.ptr, "spectest", 8) == 0) {
      wasm_val *v = (wasm_val *)&hi->gvals[g];
      if (name_eq(&im->field, "global_i32")) {
        v->type = WT_I32;
        v->u.i32 = SPECTEST_GLOBAL_I32;
      } else if (name_eq(&im->field, "global_i64")) {
        v->type = WT_I64;
        v->u.i64 = SPECTEST_GLOBAL_I64;
      } else if (name_eq(&im->field, "global_f32")) {
        v->type = WT_F32;
        v->u.f32_bits = SPECTEST_GLOBAL_F32_BITS;
      } else if (name_eq(&im->field, "global_f64")) {
        v->type = WT_F64;
        v->u.f64_bits = SPECTEST_GLOBAL_F64_BITS;
      }
    }
    g++;
  }
}

static void host_imports_free(wasm_host_imports *hi) {
  free(hi->fns);
  free(hi->ctxs);
  free((void *)hi->gvals);
}

/* -------------------------------------------------- resident instances */

#define MAX_INSTANCES 64

typedef struct inst_ent {
  wasm_instance *inst;
  wasm_module *mod;
  char id[64];
} inst_ent;

static inst_ent insts[MAX_INSTANCES];
static int ninsts;

static inst_ent *find_inst(const char *id) {
  for (int i = 0; i < ninsts; i++)
    if (strcmp(insts[i].id, id) == 0)
      return &insts[i];
  return NULL;
}

static void drop_inst(int i) {
  wasm_instance_free(insts[i].inst);
  wasm_module_free(insts[i].mod);
  memmove(&insts[i], &insts[i + 1],
          (size_t)(ninsts - i - 1) * sizeof(insts[0]));
  ninsts--;
}

/* ----- cross-instance linking (wast `register`): func imports ---- */

/* registered module names -> instance id (wast `register NAME`) */
#define MAX_REGS 64
static struct {
  uint8_t name[128];
  uint32_t name_len;
  char id[64];
} regs[MAX_REGS];
static uint32_t nregs;

static void set_reg(const uint8_t *name, uint32_t name_len, const char *id) {
  uint32_t i;
  for (i = 0; i < nregs; i++)
    if (regs[i].name_len == name_len &&
        memcmp(regs[i].name, name, name_len) == 0)
      break;
  if (i == nregs) {
    if (nregs < MAX_REGS)
      nregs++;
    i = nregs - 1;
  }
  memcpy(regs[i].name, name, name_len);
  regs[i].name_len = name_len;
  snprintf(regs[i].id, sizeof(regs[i].id), "%s", id);
}

static int find_reg(const uint8_t *name, uint32_t name_len) {
  for (uint32_t i = 0; i < nregs; i++)
    if (regs[i].name_len == name_len &&
        memcmp(regs[i].name, name, name_len) == 0)
      return (int)i;
  return -1;
}

/* one cross-instance import: re-enter the registered instance's
 * engine for the exported function. The ctx holds the SOURCE
 * instance's protocol id + export; the instance is re-resolved on
 * every call so dropped instances cannot dangle. */
typedef struct {
  char id[64];
  const wexport *e;
} xlink;

static void hostfn_link(void *hctx, wctx *t, const wasm_val *pv, uint32_t np,
                        wasm_val *rv, uint32_t nr) {
  const xlink *l = (const xlink *)hctx;
  const inst_ent *src = find_inst(l->id);
  char ebuf[128];
  int r;
  if (!src) {
    t->trap = WTRAP_INTERNAL; /* registered instance gone */
    t->stop = 1;
    return;
  }
  if (wasm_instance_busy(src->inst)) {
    /* mutual recursion into a busy instance: each instance has ONE
     * engine ctx; refuse rather than corrupt it */
    t->trap = WTRAP_EXHAUSTED_CALLS;
    t->stop = 1;
    return;
  }
  r = wasm_instance_run_export(src->inst, l->e, pv, np, rv, nr, ebuf,
                               sizeof(ebuf));
  if (r) {
    t->trap = r; /* propagate the callee's trap */
    t->stop = 1;
  }
}

static int tool_functype_eq(const wfunctype *a, const wfunctype *b) {
  if (a->nparams != b->nparams || a->nresults != b->nresults)
    return 0;
  return !memcmp(a->params, b->params, a->nparams) &&
         !memcmp(a->results, b->results, a->nresults);
}

static void fill_host_imports(const wasm_module *m, wasm_host_imports *hi) {
  wasi_backend *be = (wasi_backend *)malloc(sizeof(*be));
  *be = posix_be(); /* quiet: args/env empty */
  wasi_p1_install(m, hi, be);
  for (uint32_t k = 0, i = 0; i < m->nimports; i++) {
    const wimport *im = &m->imports[i];
    if (im->kind != WK_FUNC)
      continue;
    if (!hi->fns[k]) {
      int ri = find_reg((const uint8_t *)im->mod.ptr, im->mod.len);
      const inst_ent *src = ri >= 0 ? find_inst(regs[ri].id) : NULL;
      const wexport *e =
          src ? wasm_module_find_export_n(
                    src->mod, (const uint8_t *)im->field.ptr, im->field.len)
              : NULL;
      if (e && e->kind == WK_FUNC &&
          tool_functype_eq(&m->types[im->typeidx],
                           &src->mod->types[src->mod->func_types[e->idx]])) {
        xlink *l = (xlink *)calloc(1, sizeof(*l));
        snprintf(l->id, sizeof(l->id), "%s", regs[ri].id);
        l->e = e;
        hi->fns[k] = hostfn_link;
        hi->ctxs[k] = l;
      } else if (im->mod.len == 8 && memcmp(im->mod.ptr, "spectest", 8) == 0) {
        hi->fns[k] = st_print;
      } else {
        hi->fns[k] = st_nop;
      }
    }
    k++;
  }
}

/* -------------------------------------------------------------- helpers */

/* sentinel for non-null host refs passed as args (real hostrefs are not
 * supported; presence/absence is all the runtime can observe) */
static char dummy_ref;

static int parse_val(const char *type, const char *vs, wasm_val *out) {
  if (strcmp(type, "i32") == 0) {
    *out = (wasm_val){.type = WT_I32, .u.i32 = (uint32_t)(int32_t)strtoll(vs, NULL, 10)};
    return 0;
  }
  if (strcmp(type, "i64") == 0) {
    *out = (wasm_val){.type = WT_I64, .u.i64 = strtoull(vs, NULL, 10)};
    return 0;
  }
  if (strcmp(type, "f32") == 0) {
    /* wast2json emits f32/f64 as raw bit patterns */
    *out = (wasm_val){.type = WT_F32,
                      .u.f32_bits = (uint32_t)strtoull(vs, NULL, 10)};
    return 0;
  }
  if (strcmp(type, "f64") == 0) {
    *out = (wasm_val){.type = WT_F64, .u.f64_bits = strtoull(vs, NULL, 10)};
    return 0;
  }
  if (strcmp(type, "funcref") == 0 || strcmp(type, "externref") == 0) {
    *out = (wasm_val){.type = WT_FUNCREF,
                      .u.ref = strcmp(vs, "null") == 0 ? NULL : &dummy_ref};
    if (strcmp(type, "externref") == 0) {
      out->type = WT_EXTERNREF;
      /* host extern values are plain integers (wast (ref.extern N));
       * identity is observable via table.get/set round-trips */
      if (strcmp(vs, "null") != 0)
        out->u.ref = (void *)(uintptr_t)strtoull(vs, NULL, 10);
    }
    return 0;
  }
  return -1;
}

#define MAXV 32 /* func.wast large-sig: 17 params */

/* parse "type:value,type:value,..." or "-" into out[MAXV], count in *n */
static int parse_val_list(const char *list, wasm_val out[MAXV], uint32_t *n) {
  char buf[1024];
  char *tok, *save = NULL;
  *n = 0;
  if (strcmp(list, "-") == 0)
    return 0;
  if (strlen(list) >= sizeof(buf))
    return -1;
  strcpy(buf, list);
  for (tok = strtok_r(buf, ",", &save); tok && *n < MAXV;
       tok = strtok_r(NULL, ",", &save)) {
    char *colon = strchr(tok, ':');
    if (!colon)
      return -1;
    *colon = 0;
    if (parse_val(tok, colon + 1, &out[*n]))
      return -1;
    (*n)++;
  }
  return 0;
}

/* format one value in wast2json conventions (see protocol doc above) */
static void fmt_val(char *out, size_t n, const wasm_val *v) {
  switch (v->type) {
  case WT_I32:
    snprintf(out, n, "i32:%d", v->u.i32);
    break;
  case WT_I64:
    snprintf(out, n, "i64:%llu", (unsigned long long)v->u.i64);
    break;
  case WT_F32:
    snprintf(out, n, "f32:%u", v->u.f32_bits);
    break;
  case WT_F64:
    snprintf(out, n, "f64:%llu", (unsigned long long)v->u.f64_bits);
    break;
  case WT_FUNCREF:
    snprintf(out, n, "%s", v->u.ref ? "ref:nonnull" : "ref:null");
    break;
  case WT_EXTERNREF:
    /* host extern identity: the integer the caller passed (or 0 =
     * ref.null extern); null and 0 are the same host value here */
    snprintf(out, n, "extern:%llu",
             v->u.ref ? (unsigned long long)(uintptr_t)v->u.ref : 0ull);
    break;
  default:
    snprintf(out, n, "%s", v->u.ref ? "ref:nonnull" : "ref:null");
  }
}

/* decode + validate + instantiate; result kept resident under id */
static int load_instance(const char *id, const char *path, char *err,
                         size_t errsz) {
  size_t len;
  uint8_t *buf = read_file(path, &len);
  wasm_module *m;
  wasm_instance *in;

  if (!buf) {
    snprintf(err, errsz, "cannot read %s", path);
    return -1;
  }
  m = wasm_module_decode(buf, len, &libcal, err, errsz);
  free(buf);
  if (!m)
    return -1;
  if (wasm_module_validate(m, err, errsz)) {
    wasm_module_free(m);
    return -1;
  }
  wasm_host_imports hi;
  host_imports_new(m, &hi);
  fill_host_imports(m, &hi);
  in = wasm_instance_new_backend(m, &hi, NULL, &libcal, g_backend, err, errsz);
  host_imports_free(&hi);
  if (!in) {
    wasm_module_free(m);
    return -1;
  }
  inst_ent *old = find_inst(id);
  if (old)
    drop_inst((int)(old - insts));
  if (ninsts == MAX_INSTANCES)
    drop_inst(0); /* oldest */
  snprintf(insts[ninsts].id, sizeof(insts[0].id), "%s", id);
  insts[ninsts].inst = in;
  insts[ninsts].mod = m;
  ninsts++;
  return 0;
}

/* field names arrive hex-encoded on the protocol (they may contain
 * spaces, control bytes or NUL); decode into name/name_len */
static int hexdigit(char c) {
  if (c >= '0' && c <= '9')
    return c - '0';
  if (c >= 'a' && c <= 'f')
    return c - 'a' + 10;
  if (c >= 'A' && c <= 'F')
    return c - 'A' + 10;
  return -1;
}

static int hex_to_bytes(const char *hex, uint8_t *out, size_t cap,
                        uint32_t *out_len) {
  size_t n = strlen(hex);
  if (n & 1 || n / 2 > cap)
    return -1;
  for (size_t i = 0; i < n; i += 2) {
    int hi, lo;
    hi = hexdigit(hex[i]);
    lo = hexdigit(hex[i + 1]);
    if (hi < 0 || lo < 0)
      return -1;
    out[i / 2] = (uint8_t)((hi << 4) | lo);
  }
  *out_len = (uint32_t)(n / 2);
  return 0;
}

/* decode a protocol field name: "--" is the EMPTY name (a real
 * empty hex token would be eaten by tokenization); anything else
 * must be valid hex */
static int decode_field(const char *tok, uint8_t *out, size_t cap,
                        uint32_t *out_len) {
  if (strcmp(tok, "--") == 0) {
    *out_len = 0;
    return 0;
  }
  return hex_to_bytes(tok, out, cap, out_len);
}

/* returns 0 ok, >0 trap code, -1 error */
static int do_invoke(const char *id, const uint8_t *field, uint32_t field_len,
                     wasm_val args[], uint32_t nargs, wasm_val results[MAXV],
                     uint32_t *nr, char *err, size_t errsz) {
  inst_ent *ie = find_inst(id);
  const wexport *e;
  const wfunctype *ft;

  if (!ie) {
    snprintf(err, errsz, "no instance '%s'", id);
    return -1;
  }
  e = wasm_module_find_export_n(ie->mod, field, field_len);
  if (!e || e->kind != WK_FUNC) {
    snprintf(err, errsz, "unknown function (hex name, %u bytes)", field_len);
    return -1;
  }
  ft = &ie->mod->types[ie->mod->func_types[e->idx]];
  *nr = ft->nresults;
  if (nargs != ft->nparams) {
    snprintf(err, errsz, "arg count mismatch (%u vs %u)", nargs, ft->nparams);
    return -1;
  }
  return wasm_instance_run_export(ie->inst, e, args, nargs, results, *nr, err,
                                  errsz);
}

/* -------------------------------------------------------------- serve */

static int cmd_serve(void) { /* g_backend already parsed */
  char line[4096];
  char err[256];
  char vbuf[64];

  setvbuf(stdout, NULL, _IOLBF, 0);
  while (fgets(line, sizeof(line), stdin)) {
    char *tok[5];
    char *save = NULL;
    int nt = 0;
    char *eol = strchr(line, '\n');

    if (eol)
      *eol = 0;
    for (tok[nt] = strtok_r(line, " ", &save); tok[nt] && nt < 5;
         tok[++nt] = strtok_r(NULL, " ", &save))
      ;
    if (nt == 0 || tok[0][0] == '#')
      continue;
    err[0] = 0;

    if (strcmp(tok[0], "load") == 0 && nt >= 3) {
      if (load_instance(tok[1], tok[2], err, sizeof(err)))
        printf("err %s\n", err);
      else
        printf("ok\n");
    } else if (strcmp(tok[0], "register") == 0 && nt >= 3) {
      /* register NAME(HEX) ID: expose ID's exports under NAME for
       * later modules' imports (wast `register`) */
      uint8_t name[128];
      uint32_t name_len;
      if (decode_field(tok[1], name, sizeof(name), &name_len)) {
        printf("err bad name hex\n");
      } else if (!find_inst(tok[2])) {
        printf("err no instance %s\n", tok[2]);
      } else {
        set_reg(name, name_len, tok[2]);
        printf("ok\n");
      }
    } else if (strcmp(tok[0], "invoke") == 0 && nt >= 4) {
      wasm_val args[MAXV], results[MAXV];
      uint32_t nargs = 0, nr = 0, field_len;
      uint8_t field[512];
      if (decode_field(tok[2], field, sizeof(field), &field_len)) {
        printf("err bad field hex\n");
        continue;
      }
      if (parse_val_list(tok[3], args, &nargs)) {
        printf("err bad arg list\n");
        continue;
      }
      int r = do_invoke(tok[1], field, field_len, args, nargs, results, &nr,
                        err, sizeof(err));
      if (r == 0) {
        int stopped = 0;
        uint32_t code =
            wasm_instance_exit_code(find_inst(tok[1])->inst, &stopped);
        if (stopped) {
          printf("exit %u\n", code);
          continue;
        }
        printf("ok");
        for (uint32_t i = 0; i < nr; i++) {
          fmt_val(vbuf, sizeof(vbuf), &results[i]);
          printf(" %s", vbuf);
        }
        printf("\n");
      } else if (r > 0) {
        printf("trap %s\n", wasm_trap_name(r));
      } else {
        printf("err %s\n", err);
      }
    } else if (strcmp(tok[0], "get") == 0 && nt >= 3) {
      /* get ID FIELDHEX -> ok TYPE:VAL (exported global) */
      inst_ent *ie = find_inst(tok[1]);
      const wexport *e;
      uint32_t field_len;
      uint8_t field[512];
      wasm_val v;
      if (!ie || decode_field(tok[2], field, sizeof(field), &field_len)) {
        printf("err bad get\n");
        continue;
      }
      e = wasm_module_find_export_n(ie->mod, field, field_len);
      if (!e || e->kind != WK_GLOBAL ||
          wasm_instance_get_global(ie->inst, e->idx, &v)) {
        printf("err unknown global\n");
        continue;
      }
      fmt_val(vbuf, sizeof(vbuf), &v);
      printf("ok %s\n", vbuf);
    } else if (strcmp(tok[0], "set") == 0 && nt >= 4) {
      /* set ID FIELDHEX TYPE:VALUE -> ok (exported global) */
      inst_ent *ie = find_inst(tok[1]);
      const wexport *e;
      uint32_t field_len;
      uint8_t field[512];
      wasm_val v;
      char vtype[16];
      if (!ie || decode_field(tok[2], field, sizeof(field), &field_len)) {
        printf("err bad set\n");
        continue;
      }
      e = wasm_module_find_export_n(ie->mod, field, field_len);
      if (!e || e->kind != WK_GLOBAL) {
        printf("err unknown global\n");
        continue;
      }
      {
        char *colon = strchr(tok[3], ':');
        if (!colon || (size_t)(colon - tok[3]) >= sizeof(vtype)) {
          printf("err bad value\n");
          continue;
        }
        memcpy(vtype, tok[3], (size_t)(colon - tok[3]));
        vtype[colon - tok[3]] = 0;
        if (parse_val(vtype, colon + 1, &v)) {
          printf("err bad value\n");
          continue;
        }
      }
      if (wasm_instance_set_global(ie->inst, e->idx, &v)) {
        printf("err set failed\n");
        continue;
      }
      printf("ok\n");
    } else if (strcmp(tok[0], "validate") == 0 && nt >= 2) {
      size_t blen;
      uint8_t *buf = read_file(tok[1], &blen);
      wasm_module *m;
      if (!buf) {
        printf("err cannot read %s\n", tok[1]);
        continue;
      }
      m = wasm_module_decode(buf, blen, &libcal, err, sizeof(err));
      free(buf);
      if (!m) {
        printf("bad %s\n", err);
        continue;
      }
      if (wasm_module_validate(m, err, sizeof(err))) {
        printf("bad %s\n", err);
        wasm_module_free(m);
        continue;
      }
      printf("ok\n");
      wasm_module_free(m);
    } else if (strcmp(tok[0], "free") == 0 && nt >= 2) {
      inst_ent *ie = find_inst(tok[1]);
      if (ie) {
        drop_inst((int)(ie - insts));
        printf("ok\n");
      } else {
        printf("err no instance\n");
      }
    } else {
      printf("err bad command\n");
    }
    fflush(stdout);
  }
  return 0;
}

/* --------------------------------------------------------------- cmds */

static int cmd_validate(const char *path) {
  size_t len;
  uint8_t *buf = read_file(path, &len);
  char err[256];
  err[0] = 0;
  wasm_module *m;

  if (!buf) {
    fprintf(stderr, "cannot read %s\n", path);
    return 2;
  }
  m = wasm_module_decode(buf, len, &libcal, err, sizeof(err));
  free(buf);
  if (!m) {
    printf("malformed: %s\n", err);
    return 1;
  }
  if (wasm_module_validate(m, err, sizeof(err))) {
    printf("invalid: %s\n", err);
    wasm_module_free(m);
    return 1;
  }
  printf("ok\n");
  wasm_module_free(m);
  return 0;
}

static void dump_puts(void *ctx, const char *s) {
  (void)ctx;
  fputs(s, stdout);
}

static int cmd_dump(const char *path) {
  size_t len;
  uint8_t *buf = read_file(path, &len);
  char err[256];
  err[0] = 0;
  wasm_module *m;

  if (!buf) {
    fprintf(stderr, "cannot read %s\n", path);
    return 2;
  }
  m = wasm_module_decode(buf, len, &libcal, err, sizeof(err));
  free(buf);
  if (!m) {
    printf("malformed: %s\n", err);
    return 1;
  }
  printf("module: %u types, %u imports (%u func), %u funcs, %u tables, "
         "%u mems, %u globals, %u exports, %u elems, %u datas%s\n",
         m->ntypes, m->nimports, m->nimp_funcs, m->nfuncs, m->ntables, m->nmems,
         m->nglobals, m->nexports, m->nelems, m->ndatas,
         m->has_start ? ", start" : "");
  for (uint32_t i = 0; i < m->nexports; i++) {
    const wexport *e = &m->exports[i];
    printf("export[%u]: %.*s kind=%u idx=%u\n", i, e->name.len, e->name.ptr,
           e->kind, e->idx);
  }
  if (wasm_module_validate(m, err, sizeof(err))) {
    printf("invalid: %s\n", err);
    wasm_module_free(m);
    return 1;
  }
  wasm_host_imports hi;
  host_imports_new(m, &hi);
  fill_host_imports(m, &hi);
  wasm_instance *in = wasm_instance_new_backend(m, &hi, NULL, &libcal,
                                                g_backend, err, sizeof(err));
  host_imports_free(&hi);
  if (!in) {
    printf("instantiate failed: %s\n", err);
    wasm_module_free(m);
    return 1;
  }
  wdump d = {.puts = dump_puts, .ctx = NULL};
  for (uint32_t i = m->nimp_funcs; i < m->nimp_funcs + m->nfuncs; i++) {
    printf("func[%u]\n", i);
    wasm_instance_dump_ir(in, i, &d);
  }
  wasm_instance_free(in);
  wasm_module_free(m);
  return 0;
}

static int cmd_run(const char *path, int argc, char **argv) {
  size_t len;
  uint8_t *buf = read_file(path, &len);
  char err[256];
  err[0] = 0;
  wasm_module *m;
  wasm_instance *in;
  const char *func = "_start";

  if (argc > 1 && strcmp(argv[0], "--func") == 0) {
    func = argv[1];
    argv += 2;
    argc -= 2;
  }
  if (!buf) {
    fprintf(stderr, "cannot read %s\n", path);
    return 2;
  }
  m = wasm_module_decode(buf, len, &libcal, err, sizeof(err));
  free(buf);
  if (!m) {
    fprintf(stderr, "malformed: %s\n", err);
    return 1;
  }
  if (wasm_module_validate(m, err, sizeof(err))) {
    fprintf(stderr, "invalid: %s\n", err);
    wasm_module_free(m);
    return 1;
  }
  wasi_backend be = posix_be();
  be.args = argv;
  be.nargs = (uint32_t)argc;
  be.envs = NULL;
  be.nenvs = 0;
  wasm_host_imports hi;
  host_imports_new(m, &hi);
  wasi_p1_install(m, &hi, &be);
  fill_host_imports(m, &hi);
  in = wasm_instance_new_backend(m, &hi, NULL, &libcal, g_backend, err,
                                 sizeof(err));
  host_imports_free(&hi);
  if (!in) {
    fprintf(stderr, "instantiate failed: %s\n", err);
    wasm_module_free(m);
    return 1;
  }
  wasm_val results[16];
  int r = wasm_instance_run(in, func, NULL, 0, results, 16, err, sizeof(err));
  int stopped = 0;
  uint32_t code = wasm_instance_exit_code(in, &stopped);
  wasm_instance_free(in);
  wasm_module_free(m);
  if (r == 0) {
    if (stopped)
      return (int)code;
    return 0;
  }
  fprintf(stderr, "run: %s\n", err);
  return 1;
}

} // namespace wasm
} // namespace moos

int main(int argc, char **argv) {
  using namespace moos::wasm;
  if (argc >= 2 && strcmp(argv[1], "serve") == 0) {
    int i = 2;
    if (i + 1 < argc && strcmp(argv[i], "--backend") == 0) {
      g_backend = argv[i + 1];
      i += 2;
    }
    if (i != argc) {
      fprintf(stderr, "usage: %s serve [--backend interp|jit]\n", argv[0]);
      return 2;
    }
    if (g_backend && strcmp(g_backend, "jit") == 0 && !wasm_jit_available()) {
      fprintf(stderr, "no jit backend on this host\n");
      return 2;
    }
    return cmd_serve();
  }
  if (argc < 3) {
    fprintf(stderr,
            "usage: %s {validate|dump|run} FILE [args...]\n"
            "       %s serve            (line protocol on stdio)\n",
            argv[0], argv[0]);
    return 2;
  }
  wasm_alloc_libc = libcal;
  if (strcmp(argv[1], "validate") == 0)
    return cmd_validate(argv[2]);
  if (strcmp(argv[1], "dump") == 0)
    return cmd_dump(argv[2]);
  if (strcmp(argv[1], "run") == 0)
    return cmd_run(argv[2], argc - 3, argv + 3);
  if (strcmp(argv[1], "serve") == 0)
    return cmd_serve();
  fprintf(stderr, "unknown command %s\n", argv[1]);
  return 2;
}
