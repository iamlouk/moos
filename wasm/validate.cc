/* Full spec validation (wasm/wasmspec document/core/valid).
 * Reference algorithm (spec appendix): value stack with Unknown
 * placeholders + a control stack per block frame. Scratch buffers are
 * fixed-capacity and allocated from the module's allocator (no realloc;
 * kernel-safe). Implementation limits: 100k operand height, 200k locals.
 */
#include "wasm.hh"

namespace moos {
namespace wasm {

#define VALUNKNOWN 0 /* 0 is not a valtype; used as Unknown */

#define VCAP_VALS 100000u
#define VCAP_LOCALS 200000u
#define VCAP_CTRL 1024

typedef struct {
  const uint8_t *t; /* NULL = empty */
  uint32_t n;
  uint8_t one;
} vts;

typedef struct {
  int opcode; /* 0 block 1 loop 2 if 3 else 4 func */
  vts start, end;
  uint32_t height;
  int unreachable;
} vctrl;

typedef struct {
  const wasm_module *m;
  uint8_t *vals;
  uint32_t nvals, cap;
  uint8_t *locals;
  uint32_t nlocals; /* count for the body being validated */
  uint32_t nlocals_cap;
  vctrl *ctrl; /* heap: VCAP_CTRL frames are too big for kernel
                * stacks (moosk task stacks are 16 KiB) */
  int nctrl;
  int fatal;     /* scratch exhausted */
  uint8_t *decl; /* [w_total_funcs] declared-func bitmap (ref.func) */
  char *err;
  size_t errsz;
} vst;

#ifdef MOOSK_WASM_NOFP
/* Kernel build has no fp support (TODO(fp): enable hardware FP kernel-
 * wide — rv64 mstatus.FS + lp64d objects, arm64 drop -mgeneral-regs-
 * only, x86_64 CR4.OSFXSR - plus fp save/restore in task_switch; see
 * interp.c). Until then the validator REJECTS float-typed modules so
 * the engine never meets fp code it cannot execute. */
static int nofp_type(uint8_t t) { return t == WT_F32 || t == WT_F64; }
#define NOFP_MSG "float type not supported (kernel build)"
#endif

#define VERR(msg)                                                              \
  do {                                                                         \
    if (v->err)                                                                \
      wasm_err_set(v->err, v->errsz, (msg));                                   \
    return -1;                                                                 \
  } while (0)

static vts vts_empty(void) {
  vts r = {NULL, 0, 0};
  return r;
}
/* single-type vector: the byte lives in the caller's vts.one; the
 * ctrl-frame push fixes the pointer up into the stable ctrl array. */
static void vts_one_set(vts *x, uint8_t t) {
  x->t = &x->one;
  x->one = t;
  x->n = 1;
}
static vts vts_ptr(const uint8_t *t, uint32_t n) {
  vts r = {t, n, 0};
  return r;
}

static void push_val(vst *v, uint8_t t) {
  if (v->nvals >= v->cap) {
    v->fatal = 1;
    return;
  }
  v->vals[v->nvals++] = t;
}

static int pop_val(vst *v, uint8_t *out) {
  vctrl *f = &v->ctrl[v->nctrl - 1];
  if (v->nvals == f->height) {
    if (f->unreachable) {
      *out = VALUNKNOWN;
      return 0;
    }
    return -1;
  }
  v->nvals--;
  *out = v->vals[v->nvals];
  return 0;
}

static int pop_expect(vst *v, uint8_t expect, uint8_t *out) {
  uint8_t actual;
  if (pop_val(v, &actual))
    return -1;
  if (actual != VALUNKNOWN && expect != VALUNKNOWN && actual != expect)
    return -1;
  if (out)
    *out = actual;
  return 0;
}

static void push_vals(vst *v, vts ts) {
  for (uint32_t i = 0; i < ts.n; i++)
    push_val(v, ts.t[i]);
}

static int pop_vals(vst *v, vts ts) {
  for (uint32_t i = ts.n; i > 0; i--)
    if (pop_expect(v, ts.t[i - 1], NULL))
      return -1;
  return 0;
}

/* pop ts, then push back the ACTUAL types popped: polymorphic
 * bottoms (VALUNKNOWN) stay bottom, so labels of the same arity but
 * different value types are accepted after unreachable (algorithm.rst
 * br_table: push_vals(pop_vals(label_types))) */
static int pop_vals_keep(vst *v, vts ts) {
  uint8_t *actual;
  if (!ts.n)
    return 0;
  actual = (uint8_t *)v->m->al->alloc(v->m->al->ctx, ts.n);
  if (!actual)
    return -1;
  for (uint32_t i = ts.n; i > 0; i--)
    if (pop_expect(v, ts.t[i - 1], &actual[i - 1])) {
      v->m->al->free(v->m->al->ctx, actual);
      return -1;
    }
  for (uint32_t i = 0; i < ts.n; i++)
    push_val(v, actual[i]);
  v->m->al->free(v->m->al->ctx, actual);
  return 0;
}

static vts label_types(const vctrl *f) {
  return f->opcode == 1 /* loop */ ? f->start : f->end;
}

static void vunreachable(vst *v) {
  vctrl *f = &v->ctrl[v->nctrl - 1];
  v->nvals = f->height;
  f->unreachable = 1;
}

static uint32_t nimp_globals(const wasm_module *m) {
  uint32_t n = 0;
  for (uint32_t i = 0; i < m->nimports; i++)
    if (m->imports[i].kind == WK_GLOBAL)
      n++;
  return n;
}

static int global_import_by_idx(const wasm_module *m, uint32_t idx,
                                const wimport **out) {
  uint32_t seen = 0;
  for (uint32_t i = 0; i < m->nimports; i++) {
    if (m->imports[i].kind != 3)
      continue;
    if (seen == idx) {
      *out = &m->imports[i];
      return 0;
    }
    seen++;
  }
  return -1;
}

/* ------------------------------------------------------------ const exprs */

/* Validate a constant expression (global init / elem+data offset).
 * Extended-const arithmetic (i32/i64 add/sub/mul) is allowed; the
 * expression must produce exactly one value of type `want`.
 * glimit bounds the global.get index space: imported + already
 * declared globals for global inits, all globals for elem/data. */
static int check_const_expr(const wasm_module *m, const uint8_t *p, size_t len,
                            uint8_t want, uint32_t glimit, uint8_t *decl,
                            char *err, size_t errsz) {
  wcur c = {p, p + len};
  uint8_t stack[16];
  int depth = 0;

  for (;;) {
    uint8_t op;
    if (c.p >= c.end) {
      wasm_err_set(err, errsz, "unexpected end");
      return -1;
    }
    op = *c.p++;
    switch (op) {
    case WOP_I32_CONST: {
      int32_t x;
      if (w_s32(&c, &x))
        return -1;
      if (depth == 16)
        goto overflow;
      stack[depth++] = WT_I32;
      break;
    }
    case WOP_I64_CONST: {
      int64_t x;
      if (w_s64(&c, &x))
        return -1;
      if (depth == 16)
        goto overflow;
      stack[depth++] = WT_I64;
      break;
    }
    case WOP_F32_CONST:
#ifdef MOOSK_WASM_NOFP
      wasm_err_set(err, errsz, NOFP_MSG);
      return -1;
#endif
      if (w_skip_bytes(&c, 4))
        return -1;
      if (depth == 16)
        goto overflow;
      stack[depth++] = WT_F32;
      break;
    case WOP_F64_CONST:
#ifdef MOOSK_WASM_NOFP
      wasm_err_set(err, errsz, NOFP_MSG);
      return -1;
#endif
      if (w_skip_bytes(&c, 8))
        return -1;
      if (depth == 16)
        goto overflow;
      stack[depth++] = WT_F64;
      break;
    case WOP_GLOBAL_GET: {
      /* immutable global (imported or module-defined) */
      uint32_t idx;
      uint32_t nimp = nimp_globals(m);
      if (w_u32(&c, &idx))
        return -1;
      if (idx >= glimit)
        return -1;
      if (idx < nimp) {
        const wimport *gi = NULL;
        global_import_by_idx(m, idx, &gi);
        if (gi->mut) {
          wasm_err_set(err, errsz,
                   "constant expression "
                   "required");
          return -1;
        }
        if (depth == 16)
          goto overflow;
        stack[depth++] = gi->gt;
      } else {
        const wglobal *g = &m->globals[idx - nimp];
        if (g->mut) {
          wasm_err_set(err, errsz,
                   "constant expression "
                   "required");
          return -1;
        }
        if (depth == 16)
          goto overflow;
        stack[depth++] = g->type;
      }
      break;
    }
    case WOP_REF_NULL: {
      uint8_t ht;
      if (c.p >= c.end || (!wt_is_ref(*c.p)))
        return -1;
      ht = *c.p++;
      if (depth == 16)
        goto overflow;
      stack[depth++] = ht;
      break;
    }
    case WOP_REF_FUNC: {
      uint32_t fi;
      if (w_u32(&c, &fi) || fi >= w_total_funcs(m))
        return -1;
      /* a ref.func in a const expr (global/table init) DECLARES the
       * function for the whole module (spec: C.refs collects funcidx
       * occurring outside function bodies) */
      if (decl)
        decl[fi] = 1;
      if (depth == 16)
        goto overflow;
      stack[depth++] = WT_FUNCREF;
      break;
    }
    case WOP_I32_ADD:
    case WOP_I32_SUB:
    case WOP_I32_MUL:
      if (depth < 2 || stack[depth - 1] != WT_I32 ||
          stack[depth - 2] != WT_I32) {
        wasm_err_set(err, errsz, "type mismatch");
        return -1;
      }
      stack[depth - 2] = WT_I32;
      depth--;
      break;
    case WOP_I64_ADD:
    case WOP_I64_SUB:
    case WOP_I64_MUL:
      if (depth < 2 || stack[depth - 1] != WT_I64 ||
          stack[depth - 2] != WT_I64) {
        wasm_err_set(err, errsz, "type mismatch");
        return -1;
      }
      stack[depth - 2] = WT_I64;
      depth--;
      break;
    case WOP_END:
      goto done;
    default:
      wasm_err_set(err, errsz, "constant expression required");
      return -1;
    }
  }
done:
  if (c.p != c.end) {
    wasm_err_set(err, errsz, "unexpected end");
    return -1;
  }
  if (depth != 1 || stack[0] != want) {
    wasm_err_set(err, errsz, "type mismatch");
    return -1;
  }
  return 0;
overflow:
  wasm_err_set(err, errsz, "constant expression too deeply nested");
  return -1;
}

/* ---------------------------------------------------------- instructions */

/* blocktype: WOP_MEMORY_GROW = empty, valtype, or s33 typeidx */
/* after copying a frame into the ctrl stack, repoint single-type
 * vectors (whose .t pointed at the caller's local) into the frame */
static void vctrl_fixup(vctrl *f, const vts *local_start,
                        const vts *local_end) {
  if (f->start.t == &local_start->one) {
    f->start.one = local_start->one;
    f->start.t = &f->start.one;
  }
  if (f->end.t == &local_end->one) {
    f->end.one = local_end->one;
    f->end.t = &f->end.one;
  }
}

static int rd_blocktype(vst *v, wcur *c, vts *start, vts *end) {
  int64_t bt;
  if (c->p >= c->end)
    VERR("unexpected end");
  if (*c->p == WOP_MEMORY_GROW) {
    c->p++;
    *start = vts_empty();
    *end = vts_empty();
    return 0;
  }
  if (wt_is_num(*c->p) || wt_is_ref(*c->p)) {
#ifdef MOOSK_WASM_NOFP
    if (nofp_type(*c->p))
      VERR(NOFP_MSG);
#endif
    vts_one_set(end, *c->p);
    c->p++;
    *start = vts_empty();
    return 0;
  }
  if (w_s64(c, &bt))
    VERR("malformed block type");
  if (bt < 0 || (uint64_t)bt >= v->m->ntypes)
    VERR("unknown type");
  {
    const wfunctype *ft = &v->m->types[bt];
    *start = vts_ptr(ft->params, ft->nparams);
    *end = vts_ptr(ft->results, ft->nresults);
  }
  return 0;
}

/* memarg: align must fit the natural alignment; single memory only. */
static int check_memop(vst *v, wcur *c, uint32_t max_align) {
  uint32_t align, off;
  if (w_u32(c, &align) || w_u32(c, &off))
    VERR("unexpected end");
  if (align > max_align)
    VERR("alignment must not be larger than natural");
  if (v->m->nmems == 0)
    VERR("unknown memory");
  return 0;
}

#define POP1(t)                                                                \
  do {                                                                         \
    if (pop_expect(v, (t), NULL))                                              \
      VERR("type mismatch");                                                   \
  } while (0)
#define POP2(t)                                                                \
  do {                                                                         \
    if (pop_expect(v, (t), NULL) || pop_expect(v, (t), NULL))                  \
      VERR("type mismatch");                                                   \
  } while (0)

static int validate_insn(vst *v, wcur *c) {
  const wasm_module *m = v->m;
  uint8_t op;
  uint32_t u;

  if (c->p >= c->end)
    VERR("unexpected end");
  op = *c->p++;
  switch (op) {
  /* ------------------------------------------------------------ control */
  case WOP_UNREACHABLE: /* unreachable */
    vunreachable(v);
    return 0;
  case WOP_NOP: /* nop */
    return 0;
  case WOP_BLOCK:  /* block */
  case WOP_LOOP: { /* loop */
    vts start, end;
    if (rd_blocktype(v, c, &start, &end))
      return -1;
    if (pop_vals(v, start))
      VERR("type mismatch");
    if (v->nctrl == VCAP_CTRL)
      VERR("too many blocks");
    v->ctrl[v->nctrl] = (vctrl){.opcode = op == WOP_LOOP ? 1 : 0,
                                .start = start,
                                .end = end,
                                .height = v->nvals,
                                .unreachable = 0};
    vctrl_fixup(&v->ctrl[v->nctrl], &start, &end);
    v->nctrl++;
    push_vals(v, start);
    return 0;
  }
  case WOP_IF: { /* if */
    vts start, end;
    if (rd_blocktype(v, c, &start, &end))
      return -1;
    POP1(WT_I32);
    if (pop_vals(v, start))
      VERR("type mismatch");
    if (v->nctrl == VCAP_CTRL)
      VERR("too many blocks");
    v->ctrl[v->nctrl] = (vctrl){.opcode = 2,
                                .start = start,
                                .end = end,
                                .height = v->nvals,
                                .unreachable = 0};
    vctrl_fixup(&v->ctrl[v->nctrl], &start, &end);
    v->nctrl++;
    push_vals(v, start);
    return 0;
  }
  case WOP_ELSE: { /* else */
    vctrl *f;
    if (v->nctrl == 0 || v->ctrl[v->nctrl - 1].opcode != 2)
      VERR("else found without matching if");
    f = &v->ctrl[v->nctrl - 1];
    if (pop_vals(v, f->end) || v->nvals != f->height)
      VERR("type mismatch");
    /* NOTE: no unreachable() here — the else body is reachable
     * and must produce the block results (spec appendix) */
    push_vals(v, f->start);
    f->unreachable = 0; /* else body starts reachable (algorithm.rst) */
    f->opcode = 3;
    return 0;
  }
  case WOP_END: { /* end */
    vctrl f;
    if (v->nctrl == 0)
      VERR("unexpected end");
    /* pop the values while the frame is still on the ctrl
     * stack (pop_val reads ctrl[nctrl-1] for the height) */
    vctrl *fp = &v->ctrl[v->nctrl - 1];
    if (pop_vals(v, fp->end) || v->nvals != fp->height)
      VERR("type mismatch");
    /* if without else == "else epsilon end": the empty else sequence
     * types [t1*]->[t1*], so the block type must map t1* to itself
     * (if.wast "type-no-else" / empty-else cases) */
    if (fp->opcode == 2 &&
        (fp->start.n != fp->end.n ||
         (fp->end.n && memcmp(fp->start.t, fp->end.t, fp->end.n))))
      VERR("type mismatch");
    f = v->ctrl[--v->nctrl];
    if (v->nctrl == 0)
      return 1; /* function end */
    push_vals(v, f.end);
    return 0;
  }
  case WOP_BR:      /* br */
  case WOP_BR_IF: { /* br_if */
    uint32_t depth;
    if (w_u32(c, &depth))
      VERR("unexpected end");
    if (depth >= (uint32_t)v->nctrl)
      VERR("unknown label");
    if (op == WOP_BR_IF)
      POP1(WT_I32);
    {
      vts lt = label_types(&v->ctrl[v->nctrl - 1 - depth]);
      if (pop_vals(v, lt))
        VERR("type mismatch");
      push_vals(v, lt);
      if (op == WOP_BR)
        vunreachable(v);
    }
    return 0;
  }
  case WOP_BR_TABLE: { /* br_table */
    uint32_t n, depth;
    vts dflt = vts_empty();
    uint32_t arity;
    if (w_u32(c, &n))
      VERR("unexpected end");
    POP1(WT_I32);
    /* read targets first, default last */
    uint32_t depths[1024];
    if (n > 1023)
      VERR("too many labels");
    for (uint32_t i = 0; i < n; i++)
      if (w_u32(c, &depths[i]))
        VERR("unexpected end");
    if (w_u32(c, &depth))
      VERR("unexpected end");
    if (v->nctrl == 0 || depth >= (uint32_t)v->nctrl)
      VERR("unknown label");
    dflt = label_types(&v->ctrl[v->nctrl - 1 - depth]);
    arity = dflt.n;
    for (uint32_t i = 0; i < n; i++) {
      if (depths[i] >= (uint32_t)v->nctrl)
        VERR("unknown label");
      vts lt = label_types(&v->ctrl[v->nctrl - 1 - depths[i]]);
      if (lt.n != arity)
        VERR("type mismatch");
      if (pop_vals_keep(v, lt))
        VERR("type mismatch");
    }
    if (pop_vals(v, dflt))
      VERR("type mismatch");
    vunreachable(v);
    return 0;
  }
  case WOP_RETURN: { /* return */
    if (v->nctrl == 0)
      VERR("unexpected end");
    vts lt = v->ctrl[0].end; /* func results */
    if (pop_vals(v, lt))
      VERR("type mismatch");
    push_vals(v, lt);
    vunreachable(v);
    return 0;
  }
  case WOP_CALL: { /* call */
    uint32_t fi;
    if (w_u32(c, &fi) || fi >= w_total_funcs(m))
      VERR("unknown function");
    {
      const wfunctype *ft = &m->types[m->func_types[fi]];
      if (pop_vals(v, vts_ptr(ft->params, ft->nparams)))
        VERR("type mismatch");
      push_vals(v, vts_ptr(ft->results, ft->nresults));
    }
    return 0;
  }
  case WOP_CALL_INDIRECT: { /* call_indirect */
    uint32_t ty, tbl;
    if (w_u32(c, &ty) || ty >= m->ntypes)
      VERR("unknown type");
    if (w_u32(c, &tbl) || tbl >= m->ntables)
      VERR("unknown table");
    if (m->tables[tbl].reftype != WT_FUNCREF)
      VERR("type mismatch");
    POP1(WT_I32);
    {
      const wfunctype *ft = &m->types[ty];
      if (pop_vals(v, vts_ptr(ft->params, ft->nparams)))
        VERR("type mismatch");
      push_vals(v, vts_ptr(ft->results, ft->nresults));
    }
    return 0;
  }
  /* --------------------------------------------------------- parametric */
  case WOP_DROP: /* drop */
    if (pop_expect(v, VALUNKNOWN, NULL))
      VERR("type mismatch");
    return 0;
  case WOP_SELECT: { /* select (numeric operands) */
    uint8_t a, b;
    POP1(WT_I32);
    if (pop_val(v, &b) || pop_val(v, &a))
      VERR("type mismatch");
    if ((a != VALUNKNOWN && !wt_is_num(a)) ||
        (b != VALUNKNOWN && !wt_is_num(b)) ||
        (a != VALUNKNOWN && b != VALUNKNOWN && a != b))
      VERR("type mismatch");
    push_val(v, a == VALUNKNOWN ? b : a);
    return 0;
  }
  case WOP_SELECT_T: { /* select t */
    uint8_t t;
    uint32_t n;
    if (w_u32(c, &n) || n != 1)
      VERR("invalid result arity");
    if (w_valtype(c, &t))
      VERR("unexpected end");
    POP1(WT_I32);
    POP2(t);
    push_val(v, t);
    return 0;
  }
  /* ---------------------------------------------------------- variable */
  case WOP_TABLE_GET:   /* table.get x */
  case WOP_TABLE_SET: { /* table.set x */
    uint32_t tbl;
    uint8_t rt;
    if (w_u32(c, &tbl) || tbl >= m->ntables)
      VERR("unknown table");
    rt = m->tables[tbl].reftype;
    if (!wt_is_ref(rt))
      VERR("type mismatch");
    if (op == WOP_TABLE_SET)
      POP1(rt);
    POP1(WT_I32);
    if (op == WOP_TABLE_GET)
      push_val(v, rt);
    return 0;
  }
  case WOP_LOCAL_GET: /* local.get */
    if (w_u32(c, &u) || u >= v->nlocals)
      VERR("unknown local");
    push_val(v, v->locals[u]);
    return 0;
  case WOP_LOCAL_SET:   /* local.set */
  case WOP_LOCAL_TEE: { /* local.tee */
    if (w_u32(c, &u) || u >= v->nlocals)
      VERR("unknown local");
    POP1(v->locals[u]);
    if (op == WOP_LOCAL_TEE)
      push_val(v, v->locals[u]);
    return 0;
  }
  case WOP_GLOBAL_GET: { /* global.get */
    uint32_t nimp = nimp_globals(m);
    if (w_u32(c, &u))
      VERR("unexpected end");
    if (u < nimp) {
      const wimport *gi;
      if (!global_import_by_idx(m, u, &gi))
        push_val(v, gi->gt);
      else
        VERR("unknown global");
      return 0;
    }
    u -= nimp;
    if (u >= m->nglobals)
      VERR("unknown global");
    push_val(v, m->globals[u].type);
    return 0;
  }
  case WOP_GLOBAL_SET: { /* global.set */
    uint32_t nimp = nimp_globals(m);
    if (w_u32(c, &u))
      VERR("unexpected end");
    if (u < nimp) {
      const wimport *gi;
      if (global_import_by_idx(m, u, &gi))
        VERR("unknown global");
      if (!gi->mut)
        VERR("global is immutable");
      POP1(gi->gt);
      return 0;
    }
    u -= nimp;
    if (u >= m->nglobals)
      VERR("unknown global");
    if (!m->globals[u].mut)
      VERR("global is immutable");
    POP1(m->globals[u].type);
    return 0;
  }
  /* ----------------------------------------------------------- memory */
  case WOP_I32_LOAD:
  case WOP_F32_LOAD: /* i32/f32 load: align<=2 */
    if (check_memop(v, c, 2))
      return -1;
    POP1(WT_I32);
    push_val(v, op == WOP_I32_LOAD ? WT_I32 : WT_F32);
    return 0;
  case WOP_I64_LOAD:
  case WOP_F64_LOAD: /* i64/f64 load: align<=3 */
    if (check_memop(v, c, 3))
      return -1;
    POP1(WT_I32);
    push_val(v, op == WOP_I64_LOAD ? WT_I64 : WT_F64);
    return 0;
  case WOP_I32_LOAD8_S:
  case WOP_I32_LOAD8_U: /* i32.load8: align 0 */
    if (check_memop(v, c, 0))
      return -1;
    POP1(WT_I32);
    push_val(v, WT_I32);
    return 0;
  case WOP_I32_LOAD16_S:
  case WOP_I32_LOAD16_U: /* i32.load16: align 1 */
    if (check_memop(v, c, 1))
      return -1;
    POP1(WT_I32);
    push_val(v, WT_I32);
    return 0;
  case WOP_I64_LOAD8_S:
  case WOP_I64_LOAD8_U: /* i64.load8 */
    if (check_memop(v, c, 0))
      return -1;
    POP1(WT_I32);
    push_val(v, WT_I64);
    return 0;
  case WOP_I64_LOAD16_S:
  case WOP_I64_LOAD16_U: /* i64.load16 */
    if (check_memop(v, c, 1))
      return -1;
    POP1(WT_I32);
    push_val(v, WT_I64);
    return 0;
  case WOP_I64_LOAD32_S:
  case WOP_I64_LOAD32_U: /* i64.load32 */
    if (check_memop(v, c, 2))
      return -1;
    POP1(WT_I32);
    push_val(v, WT_I64);
    return 0;
  case WOP_I32_STORE:
  case WOP_F32_STORE: /* i32/f32 store: align<=2 */
    if (check_memop(v, c, 2))
      return -1;
    POP1(op == WOP_I32_STORE ? WT_I32 : WT_F32);
    POP1(WT_I32);
    return 0;
  case WOP_I64_STORE:
  case WOP_F64_STORE: /* i64/f64 store: align<=3 */
    if (check_memop(v, c, 3))
      return -1;
    POP1(op == WOP_I64_STORE ? WT_I64 : WT_F64);
    POP1(WT_I32);
    return 0;
  case WOP_I32_STORE8:
  case WOP_I64_STORE8: /* store8 */
    if (check_memop(v, c, 0))
      return -1;
    POP1(op == WOP_I32_STORE8 ? WT_I32 : WT_I64);
    POP1(WT_I32);
    return 0;
  case WOP_I32_STORE16:
  case WOP_I64_STORE16: /* store16 */
    if (check_memop(v, c, 1))
      return -1;
    POP1(op == WOP_I32_STORE16 ? WT_I32 : WT_I64);
    POP1(WT_I32);
    return 0;
  case WOP_I64_STORE32: /* i64.store32 */
    if (check_memop(v, c, 2))
      return -1;
    POP1(WT_I64);
    POP1(WT_I32);
    return 0;
  case WOP_MEMORY_SIZE:   /* memory.size */
  case WOP_MEMORY_GROW: { /* memory.grow */
    if (w_u32(c, &u) || u != 0)
      VERR("zero flag expected");
    if (m->nmems == 0)
      VERR("unknown memory");
    if (op == WOP_MEMORY_GROW)
      POP1(WT_I32);
    push_val(v, WT_I32);
    return 0;
  }
  /* ---------------------------------------------------------- consts */
  case WOP_I32_CONST: {
    int32_t x;
    if (w_s32(c, &x))
      VERR("unexpected end");
    push_val(v, WT_I32);
    return 0;
  }
  case WOP_I64_CONST: {
    int64_t x;
    if (w_s64(c, &x))
      VERR("unexpected end");
    push_val(v, WT_I64);
    return 0;
  }
  case WOP_F32_CONST:
    if (w_skip_bytes(c, 4))
      VERR("unexpected end");
    push_val(v, WT_F32);
    return 0;
  case WOP_F64_CONST:
    if (w_skip_bytes(c, 8))
      VERR("unexpected end");
    push_val(v, WT_F64);
    return 0;
  /* --------------------------------------------------------- numeric */
  case WOP_I32_EQZ:
  case WOP_I64_EQZ: /* eqz */
    POP1(op == WOP_I32_EQZ ? WT_I32 : WT_I64);
    push_val(v, WT_I32);
    return 0;
  case WOP_I32_EQ:
  case WOP_I32_NE:
  case WOP_I32_LT_S:
  case WOP_I32_LT_U:
  case WOP_I32_GT_S:
  case WOP_I32_GT_U:
  case WOP_I32_LE_S:
  case WOP_I32_LE_U:
  case WOP_I32_GE_S:
  case WOP_I32_GE_U: /* i32 tests */
    POP2(WT_I32);
    push_val(v, WT_I32);
    return 0;
  case WOP_I64_EQ:
  case WOP_I64_NE:
  case WOP_I64_LT_S:
  case WOP_I64_LT_U:
  case WOP_I64_GT_S:
  case WOP_I64_GT_U:
  case WOP_I64_LE_S:
  case WOP_I64_LE_U:
  case WOP_I64_GE_S:
  case WOP_I64_GE_U: /* i64 tests */
    POP2(WT_I64);
    push_val(v, WT_I32);
    return 0;
  case WOP_F32_EQ:
  case WOP_F32_NE:
  case WOP_F32_LT:
  case WOP_F32_GT:
  case WOP_F32_LE:
  case WOP_F32_GE:
  case WOP_F64_EQ:
  case WOP_F64_NE:
  case WOP_F64_LT:
  case WOP_F64_GT:
  case WOP_F64_LE:
  case WOP_F64_GE:
    POP2(op <= WOP_F32_GE ? WT_F32 : WT_F64);
    push_val(v, WT_I32);
    return 0;
  case WOP_I32_CLZ:
  case WOP_I32_CTZ:
  case WOP_I32_POPCNT: /* i32 unary */
    POP1(WT_I32);
    push_val(v, WT_I32);
    return 0;
  case WOP_I32_ADD:
  case WOP_I32_SUB:
  case WOP_I32_MUL:
  case WOP_I32_DIV_S:
  case WOP_I32_DIV_U:
  case WOP_I32_REM_S:
  case WOP_I32_REM_U:
  case WOP_I32_AND:
  case WOP_I32_OR:
  case WOP_I32_XOR:
  case WOP_I32_SHL:
  case WOP_I32_SHR_S:
  case WOP_I32_SHR_U:
  case WOP_I32_ROTL:
  case WOP_I32_ROTR: /* i32 binary */
    POP2(WT_I32);
    push_val(v, WT_I32);
    return 0;
  case WOP_I64_CLZ:
  case WOP_I64_CTZ:
  case WOP_I64_POPCNT: /* i64 unary */
    POP1(WT_I64);
    push_val(v, WT_I64);
    return 0;
  case WOP_I64_ADD:
  case WOP_I64_SUB:
  case WOP_I64_MUL:
  case WOP_I64_DIV_S:
  case WOP_I64_DIV_U:
  case WOP_I64_REM_S:
  case WOP_I64_REM_U:
  case WOP_I64_AND:
  case WOP_I64_OR:
  case WOP_I64_XOR:
  case WOP_I64_SHL:
  case WOP_I64_SHR_S:
  case WOP_I64_SHR_U:
  case WOP_I64_ROTL:
  case WOP_I64_ROTR: /* i64 binary */
    POP2(WT_I64);
    push_val(v, WT_I64);
    return 0;
  case WOP_F32_ABS:
  case WOP_F32_NEG:
  case WOP_F32_CEIL:
  case WOP_F32_FLOOR:
  case WOP_F32_TRUNC:
  case WOP_F32_NEAREST:
  case WOP_F32_SQRT: /* f32 unary */
    POP1(WT_F32);
    push_val(v, WT_F32);
    return 0;
  case WOP_F32_ADD:
  case WOP_F32_SUB:
  case WOP_F32_MUL:
  case WOP_F32_DIV:
  case WOP_F32_MIN:
  case WOP_F32_MAX:
  case WOP_F32_COPYSIGN: /* f32 binary */
    POP2(WT_F32);
    push_val(v, WT_F32);
    return 0;
  case WOP_F64_ABS:
  case WOP_F64_NEG:
  case WOP_F64_CEIL:
  case WOP_F64_FLOOR:
  case WOP_F64_TRUNC:
  case WOP_F64_NEAREST:
  case WOP_F64_SQRT: /* f64 unary */
    POP1(WT_F64);
    push_val(v, WT_F64);
    return 0;
  case WOP_F64_ADD:
  case WOP_F64_SUB:
  case WOP_F64_MUL:
  case WOP_F64_DIV:
  case WOP_F64_MIN:
  case WOP_F64_MAX:
  case WOP_F64_COPYSIGN: /* f64 binary */
    POP2(WT_F64);
    push_val(v, WT_F64);
    return 0;
  case WOP_I32_WRAP_I64: /* i32.wrap_i64 */
    POP1(WT_I64);
    push_val(v, WT_I32);
    return 0;
  case WOP_I32_TRUNC_F32_S:
  case WOP_I32_TRUNC_F32_U: /* i32.trunc_f32 */
  case WOP_I32_TRUNC_F64_S:
  case WOP_I32_TRUNC_F64_U: /* i32.trunc_f64 */
    POP1((op == WOP_I32_TRUNC_F32_S || op == WOP_I32_TRUNC_F32_U) ? WT_F32
                                                                  : WT_F64);
    push_val(v, WT_I32);
    return 0;
  case WOP_I64_EXTEND_I32_S:
  case WOP_I64_EXTEND_I32_U: /* i64.extend_i32 */
    POP1(WT_I32);
    push_val(v, WT_I64);
    return 0;
  case WOP_I64_TRUNC_F32_S:
  case WOP_I64_TRUNC_F32_U: /* i64.trunc_f32 */
  case WOP_I64_TRUNC_F64_S:
  case WOP_I64_TRUNC_F64_U: /* i64.trunc_f64 */
    POP1((op == WOP_I64_TRUNC_F32_S || op == WOP_I64_TRUNC_F32_U) ? WT_F32
                                                                  : WT_F64);
    push_val(v, WT_I64);
    return 0;
  case WOP_F32_CONVERT_I32_S:
  case WOP_F32_CONVERT_I32_U: /* f32.convert_i32 */
  case WOP_F32_CONVERT_I64_S:
  case WOP_F32_CONVERT_I64_U: /* f32.convert_i64 */
    POP1((op == WOP_F32_CONVERT_I32_S || op == WOP_F32_CONVERT_I32_U) ? WT_I32
                                                                      : WT_I64);
    push_val(v, WT_F32);
    return 0;
  case WOP_F32_DEMOTE_F64: /* f32.demote_f64 */
    POP1(WT_F64);
    push_val(v, WT_F32);
    return 0;
  case WOP_F64_CONVERT_I32_S:
  case WOP_F64_CONVERT_I32_U: /* f64.convert_i32 */
  case WOP_F64_CONVERT_I64_S:
  case WOP_F64_CONVERT_I64_U: /* f64.convert_i64 */
    POP1((op == WOP_F64_CONVERT_I32_S || op == WOP_F64_CONVERT_I32_U) ? WT_I32
                                                                      : WT_I64);
    push_val(v, WT_F64);
    return 0;
  case WOP_F64_PROMOTE_F32: /* f64.promote_f32 */
    POP1(WT_F32);
    push_val(v, WT_F64);
    return 0;
  case WOP_I32_REINTERPRET_F32: /* i32.reinterpret_f32 */
    POP1(WT_F32);
    push_val(v, WT_I32);
    return 0;
  case WOP_I64_REINTERPRET_F64: /* i64.reinterpret_f64 */
    POP1(WT_F64);
    push_val(v, WT_I64);
    return 0;
  case WOP_F32_REINTERPRET_I32: /* f32.reinterpret_i32 */
    POP1(WT_I32);
    push_val(v, WT_F32);
    return 0;
  case WOP_F64_REINTERPRET_I64: /* f64.reinterpret_i64 */
    POP1(WT_I64);
    push_val(v, WT_F64);
    return 0;
  case WOP_I32_EXTEND8_S:
  case WOP_I32_EXTEND16_S: /* i32.extend{8,16}_s */
    POP1(WT_I32);
    push_val(v, WT_I32);
    return 0;
  case WOP_I64_EXTEND8_S:
  case WOP_I64_EXTEND16_S:
  case WOP_I64_EXTEND32_S: /* i64.extend{8,16,32}_s */
    POP1(WT_I64);
    push_val(v, WT_I64);
    return 0;
  default:
    VERR("illegal opcode");
  }
}

/* 0xFC-prefixed: saturating truncations (0-7) + bulk memory (8-11). */
static int validate_insn_fc(vst *v, wcur *c, uint32_t sub) {
  const wasm_module *m = v->m;
  uint32_t u, u2;

  switch (sub) {
  case WFC_I32_TRUNC_SAT_F32_S:
  case WFC_I32_TRUNC_SAT_F32_U:
    POP1(WT_F32);
    push_val(v, WT_I32);
    return 0;
  case WFC_I32_TRUNC_SAT_F64_S:
  case WFC_I32_TRUNC_SAT_F64_U:
    POP1(WT_F64);
    push_val(v, WT_I32);
    return 0;
  case WFC_I64_TRUNC_SAT_F32_S:
  case WFC_I64_TRUNC_SAT_F32_U:
    POP1(WT_F32);
    push_val(v, WT_I64);
    return 0;
  case WFC_I64_TRUNC_SAT_F64_S:
  case WFC_I64_TRUNC_SAT_F64_U:
    POP1(WT_F64);
    push_val(v, WT_I64);
    return 0;
  case WFC_MEMORY_INIT: { /* memory.init dataidx 0 */
    if (!m->has_datacount)
      VERR("data count section required");
    if (w_u32(c, &u) || w_u32(c, &u2) || u2 != 0)
      VERR("zero flag expected");
    if (m->nmems == 0)
      VERR("unknown memory");
    if (u >= m->ndatas)
      VERR("unknown data segment");
    POP1(WT_I32);
    POP1(WT_I32);
    POP1(WT_I32);
    return 0;
  }
  case WFC_DATA_DROP: { /* data.drop */
    if (!m->has_datacount)
      VERR("data count section required");
    if (w_u32(c, &u) || u >= m->ndatas)
      VERR("unknown data segment");
    return 0;
  }
  case WFC_MEMORY_COPY:   /* memory.copy */
  case WFC_MEMORY_FILL: { /* memory.fill */
    if (w_u32(c, &u) || w_u32(c, &u2) || u != 0 || u2 != 0)
      VERR("zero flag expected");
    if (m->nmems == 0)
      VERR("unknown memory");
    POP1(WT_I32);
    POP1(WT_I32);
    POP1(WT_I32);
    return 0;
  }
  case WFC_TABLE_SIZE: { /* table.size x */
    if (w_u32(c, &u) || u >= m->ntables)
      VERR("unknown table");
    push_val(v, WT_I32);
    return 0;
  }
  case WFC_TABLE_GROW: { /* table.grow x */
    uint8_t rt;
    if (w_u32(c, &u) || u >= m->ntables)
      VERR("unknown table");
    rt = m->tables[u].reftype;
    if (!wt_is_ref(rt))
      VERR("type mismatch");
    POP1(WT_I32);
    POP1(rt);
    push_val(v, WT_I32);
    return 0;
  }
  case WFC_TABLE_FILL: { /* table.fill x */
    uint8_t rt;
    if (w_u32(c, &u) || u >= m->ntables)
      VERR("unknown table");
    rt = m->tables[u].reftype;
    if (!wt_is_ref(rt))
      VERR("type mismatch");
    POP1(WT_I32); /* n */
    POP1(rt);     /* val */
    POP1(WT_I32); /* i */
    return 0;
  }
  case WFC_TABLE_COPY: { /* table.copy x(dst) y(src) */
    if (w_u32(c, &u) || w_u32(c, &u2) || u >= m->ntables || u2 >= m->ntables)
      VERR("unknown table");
    if (m->tables[u].reftype != m->tables[u2].reftype)
      VERR("type mismatch");
    POP1(WT_I32);
    POP1(WT_I32);
    POP1(WT_I32);
    return 0;
  }
  case WFC_TABLE_INIT: { /* table.init x(table) y(elem) */
    uint32_t x;
    if (w_u32(c, &u) || w_u32(c, &x) || u >= m->nelems || x >= m->ntables)
      VERR("unknown table or elem segment");
    if (m->tables[x].reftype != WT_FUNCREF)
      VERR("type mismatch");
    POP1(WT_I32);
    POP1(WT_I32);
    POP1(WT_I32);
    return 0;
  }
  case WFC_ELEM_DROP: { /* elem.drop x */
    if (w_u32(c, &u) || u >= m->nelems)
      VERR("unknown elem segment");
    return 0;
  }
  default:
    VERR("illegal opcode");
  }
}

static int validate_body(vst *v, const wfunc *f, uint32_t nparams,
                         const uint8_t *param_types, uint32_t nresults,
                         const uint8_t *result_types) {
  wcur c = {f->code, f->code + f->code_len};
  wcur lc = {f->locals, f->locals + f->locals_len};
  uint32_t nloc, pos = nparams;
  int done = 0;

  v->nvals = 0;
  v->nctrl = 1;
  v->fatal = 0;
  v->ctrl[0] = (vctrl){.opcode = 4,
                       .start = vts_empty(),
                       .end = vts_ptr(result_types, nresults),
                       .height = 0,
                       .unreachable = 0};
  for (uint32_t i = 0; i < nparams; i++)
    v->locals[i] = param_types[i];

  if (w_u32(&lc, &nloc))
    VERR("unexpected end");
  while (nloc--) {
    uint32_t cnt;
    uint8_t t;
    if (w_u32(&lc, &cnt) || w_valtype(&lc, &t))
      VERR("unexpected end");
#ifdef MOOSK_WASM_NOFP
    if (nofp_type(t))
      VERR(NOFP_MSG);
#endif
    if (pos + cnt > v->nlocals_cap)
      VERR("too many locals");
    for (uint32_t i = 0; i < cnt; i++)
      v->locals[pos++] = t;
  }
  v->nlocals = pos;

  while (!done) {
    uint8_t op;
    int r;
    if (v->fatal) {
      wasm_err_set(v->err, v->errsz, "too many locals");
      return -1;
    }
    if (c.p >= c.end) {
      wasm_err_set(v->err, v->errsz, "unexpected end");
      return -1;
    }
    op = *c.p;
#ifdef MOOSK_WASM_NOFP
    if (op == WOP_F32_LOAD || op == WOP_F64_LOAD || op == WOP_F32_STORE ||
        op == WOP_F64_STORE || op == WOP_F32_CONST || op == WOP_F64_CONST ||
        (op >= WOP_F32_EQ && op <= WOP_F64_GE) ||
        (op >= WOP_F32_ABS && op <= WOP_F64_COPYSIGN) ||
        (op >= WOP_I32_TRUNC_F32_S && op <= WOP_I32_TRUNC_F64_U) ||
        (op >= WOP_I64_TRUNC_F32_S && op <= WOP_F64_PROMOTE_F32) ||
        (op >= WOP_I32_REINTERPRET_F32 && op <= WOP_F64_REINTERPRET_I64))
      VERR(NOFP_MSG);
#endif
    if (op == WOP_PREFIX_FC) {
      uint32_t sub;
      c.p++;
      if (w_u32(&c, &sub))
        VERR("unexpected end");
#ifdef MOOSK_WASM_NOFP
      if (sub <= WFC_I64_TRUNC_SAT_F64_U)
        VERR(NOFP_MSG);
#endif
      if (validate_insn_fc(v, &c, sub))
        return -1;
      continue;
    }
    if (op == WOP_REF_NULL) { /* ref.null ht */
      uint8_t ht;
      c.p++;
      if (w_valtype(&c, &ht) || !wt_is_ref(ht))
        VERR("malformed reference type");
      push_val(v, ht);
      continue;
    }
    if (op == WOP_REF_IS_NULL) { /* ref.is_null */
      uint8_t t;
      c.p++;
      if (pop_val(v, &t))
        VERR("type mismatch");
      if (t != VALUNKNOWN && !wt_is_ref(t))
        VERR("type mismatch");
      push_val(v, WT_I32);
      continue;
    }
    if (op == WOP_REF_FUNC) { /* ref.func x */
      uint32_t fi;
      c.p++;
      if (w_u32(&c, &fi) || fi >= w_total_funcs(v->m))
        VERR("unknown function");
      /* must be declared: elem segment (any mode), global/table init
       * expr, or func export; the start function does NOT declare */
      if (v->decl && !v->decl[fi])
        VERR("undeclared function reference");
      push_val(v, WT_FUNCREF);
      continue;
    }
    r = validate_insn(v, &c);
    if (r < 0)
      return -1;
    if (r == 1)
      done = 1;
  }
  if (v->fatal) {
    wasm_err_set(v->err, v->errsz, "too many locals");
    return -1;
  }
  if (c.p != c.end) {
    wasm_err_set(v->err, v->errsz, "unexpected end");
    return -1;
  }
  return 0;
}

/* -------------------------------------------------------------- module */

int wasm_module_validate(const wasm_module *m, char *err, size_t errsz) {
  vst v;
  uint32_t i;
  uint32_t nimp_g = nimp_globals(m);

  memset(&v, 0, sizeof(v));
  v.m = m;
  v.err = err;
  v.errsz = errsz;
  v.nlocals_cap = VCAP_LOCALS;
  v.cap = VCAP_VALS;
  v.vals = (uint8_t *)m->al->alloc(m->al->ctx, VCAP_VALS);
  v.locals = (uint8_t *)m->al->alloc(m->al->ctx, VCAP_LOCALS);
  v.ctrl = (vctrl *)m->al->alloc(m->al->ctx, (size_t)VCAP_CTRL * sizeof(vctrl));
  v.decl = (uint8_t *)m->al->alloc(m->al->ctx, w_total_funcs(m));
  if (!v.vals || !v.locals || !v.ctrl || !v.decl)
    goto oom;
  memset(v.decl, 0, w_total_funcs(m));

#ifdef MOOSK_WASM_NOFP
  for (i = 0; i < m->ntypes; i++) {
    const wfunctype *ft = &m->types[i];
    for (uint32_t j = 0; j < ft->nparams; j++)
      if (nofp_type(ft->params[j])) {
        wasm_err_set(err, errsz, NOFP_MSG);
        goto bad;
      }
    for (uint32_t j = 0; j < ft->nresults; j++)
      if (nofp_type(ft->results[j])) {
        wasm_err_set(err, errsz, NOFP_MSG);
        goto bad;
      }
  }
#endif
  /* imports */
  for (i = 0; i < m->nimports; i++) {
    const wimport *im = &m->imports[i];
    switch (im->kind) {
    case WK_FUNC:
      if (im->typeidx >= m->ntypes) {
        wasm_err_set(err, errsz, "unknown type");
        goto bad;
      }
      break;
    case WK_TABLE:
      if (!wt_is_ref(im->reftype)) {
        wasm_err_set(err, errsz, "malformed reference type");
        goto bad;
      }
      if (im->table.has_max && im->table.min > im->table.max) {
        wasm_err_set(err, errsz,
                 "size minimum must not be greater "
                 "than maximum");
        goto bad;
      }
      break;
    case WK_MEMORY:
      if (im->mem.min > 65536u || (im->mem.has_max && im->mem.max > 65536u)) {
        wasm_err_set(err, errsz,
                 "memory size must be at most 65536 "
                 "pages (4GiB)");
        goto bad;
      }
      if (im->mem.has_max && im->mem.min > im->mem.max) {
        wasm_err_set(err, errsz,
                 "size minimum must not be greater "
                 "than maximum");
        goto bad;
      }
      break;
    case WK_GLOBAL:
#ifdef MOOSK_WASM_NOFP
      if (nofp_type(im->gt)) {
        wasm_err_set(err, errsz, NOFP_MSG);
        goto bad;
      }
#endif
      if (im->mut != 0 && im->mut != 1) {
        wasm_err_set(err, errsz, "malformed mutability");
        goto bad;
      }
      break;
    default:
      break;
    }
  }

  for (i = 0; i < w_total_funcs(m); i++)
    if (m->func_types[i] >= m->ntypes) {
      wasm_err_set(err, errsz, "unknown type");
      goto bad;
    }

  /* table/memory limits */
  for (i = 0; i < m->ntables; i++) {
    if (!wt_is_ref(m->tables[i].reftype)) {
      wasm_err_set(err, errsz, "unsupported table reference type");
      goto bad;
    }
    if (m->tables[i].lim.has_max &&
        m->tables[i].lim.min > m->tables[i].lim.max) {
      wasm_err_set(err, errsz,
               "size minimum must not be greater than "
               "maximum");
      goto bad;
    }
    if (m->tables[i].init &&
        check_const_expr(m, m->tables[i].init, m->tables[i].init_len,
                         m->tables[i].reftype, nimp_g + m->nglobals, v.decl,
                         err, errsz))
      goto bad;
  }
  for (i = 0; i < m->nmems; i++) {
    if (m->mems[i].min > 65536u ||
        (m->mems[i].has_max && m->mems[i].max > 65536u)) {
      wasm_err_set(err, errsz,
               "memory size must be at most 65536 pages "
               "(4GiB)");
      goto bad;
    }
    if (m->mems[i].has_max && m->mems[i].min > m->mems[i].max) {
      wasm_err_set(err, errsz,
               "size minimum must not be greater than "
               "maximum");
      goto bad;
    }
  }

  /* globals */
  for (i = 0; i < m->nglobals; i++) {
    const wglobal *g = &m->globals[i];
#ifdef MOOSK_WASM_NOFP
    if (nofp_type(g->type)) {
      wasm_err_set(err, errsz, NOFP_MSG);
      goto bad;
    }
#endif
    if (g->mut != 0 && g->mut != 1) {
      wasm_err_set(err, errsz, "malformed mutability");
      goto bad;
    }
    if (check_const_expr(m, g->init, g->init_len, g->type, nimp_g + i, v.decl,
                         err, errsz))
      goto bad;
  }

  /* exports: unique names, in-bounds indices */
  for (i = 0; i < m->nexports; i++) {
    const wexport *e = &m->exports[i];
    int ok;
    for (uint32_t j = i + 1; j < m->nexports; j++) {
      if (e->name.len == m->exports[j].name.len && e->name.len &&
          memcmp(e->name.ptr, m->exports[j].name.ptr, e->name.len) == 0) {
        wasm_err_set(err, errsz, "duplicate export name");
        goto bad;
      }
    }
    switch (e->kind) {
    case WK_FUNC:
      ok = e->idx < w_total_funcs(m);
      break;
    case WK_TABLE:
      ok = e->idx < m->ntables;
      break;
    case WK_MEMORY:
      ok = e->idx < m->nmems;
      break;
    case WK_GLOBAL:
      ok = e->idx < nimp_g + m->nglobals;
      break;
    default:
      wasm_err_set(err, errsz, "malformed export kind");
      goto bad;
    }
    if (!ok) {
      wasm_err_set(err, errsz, "unknown export index");
      goto bad;
    }
  }

  /* start */
  if (m->has_start) {
    if (m->start >= w_total_funcs(m)) {
      wasm_err_set(err, errsz, "unknown function");
      goto bad;
    }
    const wfunctype *ft = &m->types[m->func_types[m->start]];
    if (ft->nparams != 0 || ft->nresults != 0) {
      wasm_err_set(err, errsz, "start function must have type [] -> []");
      goto bad;
    }
  }

  /* element segments */
  for (i = 0; i < m->nelems; i++) {
    const welem *e = &m->elems[i];
    if (e->mode == WELEM_ACTIVE) {
      if (e->tableidx >= m->ntables) {
        wasm_err_set(err, errsz, "unknown table");
        goto bad;
      }
      if (m->tables[e->tableidx].reftype != WT_FUNCREF) {
        wasm_err_set(err, errsz, "type mismatch");
        goto bad;
      }
      if (check_const_expr(m, e->offset, e->offset_len, WT_I32,
                           nimp_g + m->nglobals, v.decl, err, errsz))
        goto bad;
    }
    for (uint32_t j = 0; j < e->nfuncs; j++) {
      const welem_entry *en = &e->funcs[j];
      switch (en->kind) {
      case WEK_NULL:
        break;
      case WEK_FUNC:
        if (en->idx >= w_total_funcs(m)) {
          wasm_err_set(err, errsz, "unknown function");
          goto bad;
        }
        break;
      case WEK_GLOBAL: {
        uint32_t nimp = nimp_globals(m);
        if (en->idx >= nimp + m->nglobals) {
          wasm_err_set(err, errsz, "unknown global");
          goto bad;
        }
        if (en->idx < nimp) {
          const wimport *gi = NULL;
          global_import_by_idx(m, en->idx, &gi);
          if (gi->mut || gi->gt != WT_FUNCREF) {
            wasm_err_set(err, errsz, "type mismatch");
            goto bad;
          }
        } else if (m->globals[en->idx - nimp].mut ||
                   m->globals[en->idx - nimp].type != WT_FUNCREF) {
          wasm_err_set(err, errsz, "type mismatch");
          goto bad;
        }
        break;
      }
      default:
        wasm_err_set(err, errsz, "type mismatch");
        goto bad;
      }
    }
  }

  /* data segments */
  for (i = 0; i < m->ndatas; i++) {
    const wdata *d = &m->datas[i];
    if (d->mode == WDATA_ACTIVE) {
      if (d->memidx >= m->nmems) {
        wasm_err_set(err, errsz, "unknown memory");
        goto bad;
      }
      if (check_const_expr(m, d->offset, d->offset_len, WT_I32,
                           nimp_g + m->nglobals, v.decl, err, errsz))
        goto bad;
    }
  }

  /* declared function references (spec C.refs): funcidx occurring in
   * the module outside function bodies -- elem segments of any mode,
   * global/table init exprs (collected by check_const_expr above),
   * and func exports. The start function does NOT declare. */
  for (i = 0; i < m->nelems; i++)
    for (uint32_t j = 0; j < m->elems[i].nfuncs; j++)
      if (m->elems[i].funcs[j].kind == WEK_FUNC &&
          m->elems[i].funcs[j].idx < w_total_funcs(m))
        v.decl[m->elems[i].funcs[j].idx] = 1;
  for (i = 0; i < m->nexports; i++)
    if (m->exports[i].kind == WK_FUNC && m->exports[i].idx < w_total_funcs(m))
      v.decl[m->exports[i].idx] = 1;

  /* code bodies */
  for (i = 0; i < m->nfuncs; i++) {
    const wfunctype *ft = &m->types[m->func_types[m->nimp_funcs + i]];
    if (validate_body(&v, &m->funcs[i], ft->nparams, ft->params, ft->nresults,
                      ft->results))
      goto bad;
  }

  m->al->free(m->al->ctx, v.vals);
  m->al->free(m->al->ctx, v.locals);
  m->al->free(m->al->ctx, v.ctrl);
  m->al->free(m->al->ctx, v.decl);
  return 0;
oom:
  wasm_err_set(err, errsz, "out of memory");
bad:
  if (v.vals)
    m->al->free(m->al->ctx, v.vals);
  if (v.locals)
    m->al->free(m->al->ctx, v.locals);
  if (v.ctrl)
    m->al->free(m->al->ctx, v.ctrl);
  m->al->free(m->al->ctx, v.decl);
  return -1;
}

} // namespace wasm
} // namespace moos
