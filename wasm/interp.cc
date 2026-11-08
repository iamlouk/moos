/* TCTI engine: compiles validated function bodies into a slot array
 * (fn ptr + immediates), then executes via guaranteed tail calls:
 * every handler ends in GO() = musttail indirect call, so the C stack
 * never grows across wasm control flow. The only normal (non-tail)
 * calls are: entry into the first handler, host imports, and the two
 * terminal slots (op_trap_end / op_finish) which plain-return through
 * the single live C frame. Branches move `arity` values to fb+height
 * and jump; calls push an explicit frame; wasm never touches the real
 * stack pointer.
 *
 * Slot invariants: i32/f32 values occupy the low 32 bits (high bits
 * zero — every producer masks); i64/f64 occupy the full slot; funcref
 * values are (u64)(uintptr_t)wcallobj*, NULL = ref.null.
 */
#include "wasm.hh"

namespace moos {
namespace wasm {

/* ------------------------------------------------------------- slot IR */
/* wslot/wtarget/wcallobj/whost/wtab/wasm_instance live in wasm.h
 * (internal section): the JIT compiler (jit.c) translates the
 * interpreter's pre-resolved slot stream and shares the engine. */

/* table.grow engine cap when the table declares no maximum: the spec
 * allows growth to fail for any reason (result -1). */
#define WTAB_GROW_CAP 0x100000u

#define GO(t, s)                                                               \
  do {                                                                         \
    const wslot *g_ = (s);                                                     \
    __attribute__((musttail)) return g_->fn((t), g_);                          \
  } while (0)

#define TRAP(t, code)                                                          \
  do {                                                                         \
    (t)->trap = (code);                                                        \
    GO((t), &trap_slot);                                                       \
  } while (0)

#define HANDLER(name) static void name(wctx *t, const wslot *pc)
/* exported handler: callable from the JIT (declared in wasm.h; the
 * musttail GO(pc->next) lands on the resume slot, which plain-returns
 * to the C caller) */
#define XHANDLER(name) void name(wctx *t, const wslot *pc)

HANDLER(op_trap_end) {
  (void)t;
  (void)pc;
  return; /* plain return: unwinds the single C frame to the runner */
}
HANDLER(op_finish) {
  (void)t;
  (void)pc;
  return;
}
static const wslot trap_slot = {.fn = op_trap_end,
                                .next = NULL,
                                .aux = NULL,
                                .a = 0,
                                .b = 0,
                                .c = 0,
                                .d = 0};
static const wslot finish_slot = {
    .fn = op_finish, .next = NULL, .aux = NULL, .a = 0, .b = 0, .c = 0, .d = 0};

#ifdef MOOSK_WASM_NOFP
/* unreachable in practice: the validator rejects fp modules in NOFP
 * builds; kept as a belt-and-suspenders trap */
HANDLER(op_float_stub) {
  (void)pc;
  TRAP(t, WTRAP_INTERNAL);
}
#endif

/* ------------------------------------------------------ value conversions */

#ifndef MOOSK_WASM_NOFP
/* NOTE: the whole fp path is compiled out under MOOSK_WASM_NOFP.
 * TODO(fp): enable hardware FP in the moosk kernel — rv64: set
 * mstatus.FS in mach_init and build these objects -mabi=lp64d;
 * arm64: drop -mgeneral-regs-only (FPEN is already on); x86_64:
 * set CR4.OSFXSR and drop -mno-sse — plus f/fcsr (q/fpcr, fxsave)
 * save/restore in each arch's task_switch, and fp enabled kernel-
 * wide, not just for wasm. Then remove MOOSK_WASM_NOFP (the
 * validator stops rejecting fp modules with it gone). */
static inline float f32_of(uint64_t s) {
  float f;
  uint32_t b = (uint32_t)s;
  __builtin_memcpy(&f, &b, 4);
  return f;
}
static inline uint64_t f32_bits(float f) {
  uint32_t b;
  __builtin_memcpy(&b, &f, 4);
  return b;
}
static inline double f64_of(uint64_t s) {
  double d;
  __builtin_memcpy(&d, &s, 8);
  return d;
}
static inline uint64_t f64_bits(double d) {
  uint64_t s;
  __builtin_memcpy(&s, &d, 8);
  return s;
}
static inline float f32_canon(float r) {
  if (r != r) {
    uint32_t b;
    __builtin_memcpy(&b, &r, 4);
    b = 0x7fc00000u | (b & 0x80000000u);
    __builtin_memcpy(&r, &b, 4);
  }
  return r;
}
static inline double f64_canon(double r) {
  if (r != r) {
    uint64_t b;
    __builtin_memcpy(&b, &r, 8);
    b = 0x7ff8000000000000ull | (b & 0x8000000000000000ull);
    __builtin_memcpy(&r, &b, 8);
  }
  return r;
}

#endif

static uint64_t val_to_slot(uint8_t type, const wasm_val *v) {
  switch (type) {
  case WT_I32:
    return (uint64_t)(uint32_t)v->u.i32;
  case WT_I64:
    return v->u.i64;
  case WT_F32:
    return (uint64_t)v->u.f32_bits;
  case WT_F64:
    return v->u.f64_bits;
  default:
    return (uint64_t)(uintptr_t)v->u.ref;
  }
}
static void slot_to_val(uint8_t type, uint64_t s, wasm_val *v) {
  v->type = type;
  switch (type) {
  case WT_I32:
    v->u.i32 = (uint32_t)s;
    break;
  case WT_I64:
    v->u.i64 = s;
    break;
  case WT_F32:
    v->u.f32_bits = (uint32_t)s;
    break;
  case WT_F64:
    v->u.f64_bits = s;
    break;
  default:
    v->u.ref = (void *)(uintptr_t)s;
    break;
  }
}

/* byte-wise LE memory access (unaligned-safe on every target, incl.
 * arm64 hvf where merged wide accesses at unaligned offsets trap) */
static inline uint32_t ld16(const uint8_t *p) {
  return (uint32_t)p[0] | (uint32_t)p[1] << 8;
}
static inline uint32_t ld32(const uint8_t *p) {
  return ld16(p) | (uint32_t)ld16(p + 2) << 16;
}
static inline uint64_t ld64(const uint8_t *p) {
  return (uint64_t)ld32(p) | (uint64_t)ld32(p + 4) << 32;
}
static inline void st8(uint8_t *p, uint32_t v) { p[0] = (uint8_t)v; }
static inline void st16(uint8_t *p, uint32_t v) {
  st8(p, v);
  st8(p + 1, v >> 8);
}
static inline void st32(uint8_t *p, uint32_t v) {
  st16(p, v);
  st16(p + 2, v >> 16);
}
static inline void st64(uint8_t *p, uint64_t v) {
  st32(p, (uint32_t)v);
  st32(p + 4, (uint32_t)(v >> 32));
}

/* ----------------------------------------------------------- fp helpers */

#ifndef MOOSK_WASM_NOFP
static float w_minf(float a, float b) {
  if (a != a || b != b)
    return f32_canon(a * b);  /* canonical NaN */
  if (a == 0.0f && b == 0.0f) /* both zeros: min picks -0 */
    return __builtin_signbitf(a) ? a : b;
  return a < b ? a : b;
}
static float w_maxf(float a, float b) {
  if (a != a || b != b)
    return f32_canon(a * b);
  if (a == 0.0f && b == 0.0f)
    return __builtin_signbitf(a) ? b : a;
  return a > b ? a : b;
}
static double w_mind(double a, double b) {
  if (a != a || b != b)
    return f64_canon(a * b);
  if (a == 0.0 && b == 0.0)
    return __builtin_signbit(a) ? a : b;
  return a < b ? a : b;
}
static double w_maxd(double a, double b) {
  if (a != a || b != b)
    return f64_canon(a * b);
  if (a == 0.0 && b == 0.0)
    return __builtin_signbit(a) ? b : a;
  return a > b ? a : b;
}
static float w_nearf(float x) {
  float t2 = __builtin_truncf(x);
  float d = x - t2;
  if (d > 0.5f)
    t2 += 1.0f;
  else if (d < -0.5f)
    t2 -= 1.0f;
  else if (d == 0.5f || d == -0.5f) {
    if ((int32_t)t2 & 1)
      t2 += (d > 0) ? 1.0f : -1.0f;
  }
  return t2;
}
static double w_neard(double x) {
  double t2 = __builtin_trunc(x);
  double d = x - t2;
  if (d > 0.5)
    t2 += 1.0;
  else if (d < -0.5)
    t2 -= 1.0;
  else if (d == 0.5 || d == -0.5) {
    if ((int64_t)t2 & 1)
      t2 += (d > 0) ? 1.0 : -1.0;
  }
  return t2;
}

#endif

/* ------------------------------------------------------------- handlers */

#define NEXT GO(t, pc->next)

#define I32BINH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    uint32_t b = (uint32_t)t->sp[-1], a = (uint32_t)t->sp[-2];                 \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = (uint32_t)(expr);                                              \
    NEXT;                                                                      \
  }
#define I64BINH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    uint64_t b = t->sp[-1], a = t->sp[-2];                                     \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = (uint64_t)(expr);                                              \
    NEXT;                                                                      \
  }
#define I32CMPH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    uint32_t b = (uint32_t)t->sp[-1], a = (uint32_t)t->sp[-2];                 \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = (expr) ? 1 : 0;                                                \
    NEXT;                                                                      \
  }
#define I64CMPH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    uint64_t b = t->sp[-1], a = t->sp[-2];                                     \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = (expr) ? 1 : 0;                                                \
    NEXT;                                                                      \
  }
#define I32UNH(nm, expr)                                                       \
  HANDLER(nm) {                                                                \
    uint32_t a = (uint32_t)t->sp[-1];                                          \
    (void)pc;                                                                  \
    t->sp[-1] = (uint32_t)(expr);                                              \
    NEXT;                                                                      \
  }
#define I64UNH(nm, expr)                                                       \
  HANDLER(nm) {                                                                \
    uint64_t a = t->sp[-1];                                                    \
    (void)pc;                                                                  \
    t->sp[-1] = (uint64_t)(expr);                                              \
    NEXT;                                                                      \
  }
#ifdef MOOSK_WASM_NOFP
#define F32BINH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
#define F32BINH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    float b = f32_of(t->sp[-1]), a = f32_of(t->sp[-2]);                        \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = f32_bits(f32_canon(expr));                                     \
    NEXT;                                                                      \
  }
#endif
#ifdef MOOSK_WASM_NOFP
#define F32UNH(nm, expr)                                                       \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
#define F32UNH(nm, expr)                                                       \
  HANDLER(nm) {                                                                \
    float a = f32_of(t->sp[-1]);                                               \
    (void)pc;                                                                  \
    t->sp[-1] = f32_bits(f32_canon(expr));                                     \
    NEXT;                                                                      \
  }
#endif
#ifdef MOOSK_WASM_NOFP
#define F32SIGNH(nm, expr)                                                     \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
/* sign-bit-only unops (abs/neg): no NaN canonicalization — the
 * payload (and for neg the sign) must be preserved bit-exactly */
#define F32SIGNH(nm, expr)                                                     \
  HANDLER(nm) {                                                                \
    float a = f32_of(t->sp[-1]);                                               \
    (void)pc;                                                                  \
    t->sp[-1] = f32_bits(expr);                                                \
    NEXT;                                                                      \
  }
#endif
#ifdef MOOSK_WASM_NOFP
#define F32SIGNH2(nm, expr)                                                    \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
#define F32SIGNH2(nm, expr)                                                    \
  HANDLER(nm) {                                                                \
    float b = f32_of(t->sp[-1]), a = f32_of(t->sp[-2]);                        \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = f32_bits(expr);                                                \
    NEXT;                                                                      \
  }
#endif
#ifdef MOOSK_WASM_NOFP
#define F32CMPH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
#define F32CMPH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    float b = f32_of(t->sp[-1]), a = f32_of(t->sp[-2]);                        \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = (expr) ? 1 : 0;                                                \
    NEXT;                                                                      \
  }
#endif
#ifdef MOOSK_WASM_NOFP
#define F64BINH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
#define F64BINH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    double b = f64_of(t->sp[-1]), a = f64_of(t->sp[-2]);                       \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = f64_bits(f64_canon(expr));                                     \
    NEXT;                                                                      \
  }
#endif
#ifdef MOOSK_WASM_NOFP
#define F64UNH(nm, expr)                                                       \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
#define F64UNH(nm, expr)                                                       \
  HANDLER(nm) {                                                                \
    double a = f64_of(t->sp[-1]);                                              \
    (void)pc;                                                                  \
    t->sp[-1] = f64_bits(f64_canon(expr));                                     \
    NEXT;                                                                      \
  }
#endif
#ifdef MOOSK_WASM_NOFP
#define F64SIGNH(nm, expr)                                                     \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
/* sign-bit-only unops (abs/neg): no NaN canonicalization */
#define F64SIGNH(nm, expr)                                                     \
  HANDLER(nm) {                                                                \
    double a = f64_of(t->sp[-1]);                                              \
    (void)pc;                                                                  \
    t->sp[-1] = f64_bits(expr);                                                \
    NEXT;                                                                      \
  }
#endif
#ifdef MOOSK_WASM_NOFP
#define F64SIGNH2(nm, expr)                                                    \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
#define F64SIGNH2(nm, expr)                                                    \
  HANDLER(nm) {                                                                \
    double b = f64_of(t->sp[-1]), a = f64_of(t->sp[-2]);                       \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = f64_bits(expr);                                                \
    NEXT;                                                                      \
  }
#endif
#ifdef MOOSK_WASM_NOFP
#define F64CMPH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    (void)pc;                                                                  \
    TRAP(t, WTRAP_INTERNAL);                                                   \
  }
#else
#define F64CMPH(nm, expr)                                                      \
  HANDLER(nm) {                                                                \
    double b = f64_of(t->sp[-1]), a = f64_of(t->sp[-2]);                       \
    (void)pc;                                                                  \
    t->sp--;                                                                   \
    t->sp[-1] = (expr) ? 1 : 0;                                                \
    NEXT;                                                                      \
  }
#endif

HANDLER(op_unreachable) {
  (void)pc;
  TRAP(t, WTRAP_UNREACHABLE);
}
HANDLER(op_push0) {
  (void)pc;
  *t->sp++ = 0;
  NEXT;
}
HANDLER(op_i32_const) {
  *t->sp++ = pc->a;
  NEXT;
}
HANDLER(op_i64_const) {
  (void)pc;
  *t->sp++ = (uint64_t)pc->a | (uint64_t)pc->b << 32;
  NEXT;
}

HANDLER(op_local_get) {
  (void)pc;
  *t->sp++ = t->fb[pc->a];
  NEXT;
}
HANDLER(op_local_set) {
  (void)pc;
  t->sp--;
  t->fb[pc->a] = *t->sp;
  NEXT;
}
HANDLER(op_local_tee) {
  (void)pc;
  t->fb[pc->a] = t->sp[-1];
  NEXT;
}
XHANDLER(op_global_get) {
  (void)pc;
  *t->sp++ = t->inst->globals[pc->a];
  NEXT;
}
XHANDLER(op_global_set) {
  (void)pc;
  t->sp--;
  t->inst->globals[pc->a] = *t->sp;
  NEXT;
}
HANDLER(op_drop) {
  (void)pc;
  t->sp--;
  NEXT;
}
HANDLER(op_select) {
  (void)pc;
  /* [a, b, cond] -> one result at the slot a occupied */
  uint64_t c = *--t->sp;
  uint64_t b = *--t->sp;
  t->sp[-1] = c ? t->sp[-1] : b;
  NEXT;
}
HANDLER(op_ref_is_null) {
  (void)pc;
  t->sp[-1] = t->sp[-1] == 0;
  NEXT;
}
XHANDLER(op_table_get) {
  const struct wtab *tb = &t->inst->tabs[pc->a];
  uint32_t idx = (uint32_t)*--t->sp;
  if (idx >= tb->len)
    TRAP(t, WTRAP_TABLE_OOB);
  *t->sp++ = (uint64_t)(uintptr_t)tb->slots[idx];
  NEXT;
}
XHANDLER(op_table_set) {
  const struct wtab *tb = &t->inst->tabs[pc->a];
  uint64_t val = *--t->sp;
  uint32_t idx = (uint32_t)*--t->sp;
  if (idx >= tb->len)
    TRAP(t, WTRAP_TABLE_OOB);
  tb->slots[idx] = (wcallobj *)(uintptr_t)val;
  NEXT;
}
XHANDLER(op_table_size) {
  *t->sp++ = t->inst->tabs[pc->a].len;
  NEXT;
}
XHANDLER(op_table_grow) {
  uint64_t n = *--t->sp;   /* delta (i32) */
  uint64_t val = *--t->sp; /* init ref */
  const wasm_module *m = t->inst->m;
  const wlimits *lim = &m->tables[pc->a].lim;
  struct wtab *tb = &t->inst->tabs[pc->a];
  uint64_t old = tb->len;
  uint64_t newlen = old + (uint32_t)n;
  uint64_t max = lim->has_max ? lim->max : WTAB_GROW_CAP;
  if (max > WTAB_GROW_CAP)
    max = WTAB_GROW_CAP;
  if (newlen > max || newlen > 0xffffffffu) {
    *t->sp++ = ~(uint64_t)0; /* -1: growth refused */
    NEXT;
  }
  wcallobj **ns = (wcallobj **)t->inst->al->alloc(t->inst->al->ctx, (newlen ? newlen : 1) *
                                                           sizeof(wcallobj *));
  if (!ns) {
    *t->sp++ = ~(uint64_t)0;
    NEXT;
  }
  if (old)
    memcpy(ns, tb->slots, old * sizeof(wcallobj *));
  for (uint64_t i = old; i < newlen; i++)
    ns[i] = (wcallobj *)(uintptr_t)val;
  if (tb->slots)
    t->inst->al->free(t->inst->al->ctx, tb->slots);
  tb->slots = ns;
  tb->len = (uint32_t)newlen;
  *t->sp++ = old;
  NEXT;
}
XHANDLER(op_table_fill) {
  const struct wtab *tb = &t->inst->tabs[pc->a];
  uint64_t n = *--t->sp, val = *--t->sp, i = *--t->sp;
  if (i + n > tb->len)
    TRAP(t, WTRAP_TABLE_OOB);
  for (uint64_t j = 0; j < n; j++)
    tb->slots[i + j] = (wcallobj *)(uintptr_t)val;
  NEXT;
}
XHANDLER(op_table_copy) {
  struct wtab *dst = &t->inst->tabs[pc->a];
  const struct wtab *src = &t->inst->tabs[pc->b];
  uint64_t n = *--t->sp, s = *--t->sp, d = *--t->sp;
  if (d + n > dst->len || s + n > src->len)
    TRAP(t, WTRAP_TABLE_OOB);
  if (dst == src && d < s) {
    for (uint64_t j = 0; j < n; j++)
      dst->slots[d + j] = src->slots[s + j];
  } else if (n) {
    memmove(dst->slots + d, src->slots + s, n * sizeof(wcallobj *));
  }
  NEXT;
}
XHANDLER(op_table_init) {
  const struct wtab *tb = &t->inst->tabs[pc->a];
  const wasm_module *m = t->inst->m;
  const welem *e = &m->elems[pc->b];
  uint32_t elen = t->inst->elem_dropped[pc->b] ? 0 : e->nfuncs;
  uint64_t n = *--t->sp, s = *--t->sp, d = *--t->sp;
  if (d + n > tb->len || s + n > elen)
    TRAP(t, WTRAP_TABLE_OOB);
  for (uint64_t j = 0; j < n; j++) {
    const welem_entry *en = &e->funcs[s + j];
    wcallobj *v;
    switch (en->kind) {
    case WEK_NULL:
      v = NULL;
      break;
    case WEK_GLOBAL:
      v = (wcallobj *)t->inst->globals[en->idx];
      break;
    default:
      v = &t->inst->cbs[en->idx];
      break;
    }
    tb->slots[d + j] = v;
  }
  NEXT;
}
XHANDLER(op_elem_drop) {
  t->inst->elem_dropped[pc->a] = 1;
  NEXT;
}
XHANDLER(op_ref_func) {
  (void)pc;
  *t->sp++ = (uint64_t)(uintptr_t)pc->aux;
  NEXT;
}

XHANDLER(op_if) {
  (void)pc;
  uint64_t c = *--t->sp;
  if (!c)
    GO(t, (const wslot *)pc->aux);
  NEXT;
}

/* move the top n values to fb+abs_height and set sp there — shared by
 * op_br/op_br_if/op_br_table and the JIT's branch sequences */
void wasm_br_move(wctx *t, uint32_t abs_height, uint32_t n) {
  uint64_t *dst = t->fb + abs_height;
  if (n)
    memmove(dst, t->sp - n, n * sizeof(uint64_t));
  t->sp = dst + n;
}

XHANDLER(op_br) {
  uint64_t *dst = t->fb + pc->a;
  uint32_t n = pc->b;
  if (n)
    memmove(dst, t->sp - n, n * sizeof(uint64_t));
  t->sp = dst + n;
  GO(t, (const wslot *)pc->aux);
}
XHANDLER(op_br_if) {
  uint64_t c = *--t->sp;
  if (!c)
    NEXT;
  uint64_t *dst = t->fb + pc->a;
  uint32_t n = pc->b;
  if (n)
    memmove(dst, t->sp - n, n * sizeof(uint64_t));
  t->sp = dst + n;
  GO(t, (const wslot *)pc->aux);
}

/* pop the br_table index and resolve the chosen target (the default
 * is entry [n]); shared with the JIT */
const wtarget *wasm_br_table_pick(wctx *t, const wslot *pc) {
  uint32_t idx = (uint32_t)*--t->sp;
  const wtarget *tab = (const wtarget *)pc->aux;
  if (idx >= pc->a)
    idx = pc->a; /* default is entry [n] */
  return &tab[idx];
}

XHANDLER(op_br_table) {
  const wtarget *e = wasm_br_table_pick(t, pc);
  if (!e->keep) {
    uint64_t *dst = t->fb + e->height;
    uint32_t n = e->arity;
    if (n)
      memmove(dst, t->sp - n, n * sizeof(uint64_t));
    t->sp = dst + n;
  }
  GO(t, e->pc);
}
/* br to the function level: the results are already on the operand
 * stack; op_ret picks them up from the top. Pure jump. */
XHANDLER(op_br_ret) {
  (void)pc;
  GO(t, (const wslot *)pc->aux);
}
/* br_if to function level: pop the condition; when taken the values
 * stay (op_ret reads the top n) */
XHANDLER(op_br_if_ret) {
  if (!*--t->sp)
    NEXT;
  GO(t, (const wslot *)pc->aux);
}

/* ret: results at top of stack move to the frame's return slot */
void wasm_ret_move(wctx *t, uint32_t n) {
  const struct wctx::wframe *fr = &t->frames[t->fp];
  if (n)
    memmove(fr->ret_sp, t->sp - n, n * sizeof(uint64_t));
  t->sp = fr->ret_sp + n;
  t->fb = fr->caller_fb;
  t->fp--;
}
XHANDLER(op_ret) {
  /* the continuation is the CALLEE's frame record (captured before
   * wasm_ret_move pops it); frames[fp] after the pop is the caller's
   * own record — a different slot with the wrong ret_pc */
  const struct wctx::wframe *fr = &t->frames[t->fp];
  wasm_ret_move(t, pc->b);
  if (t->fp < 0)
    GO(t, &finish_slot);
  GO(t, fr->ret_pc);
}

/* CALL_BODY factored so the JIT uses the same frame protocol; returns
 * a trap code or 0 (caller decides how to unwind) */
int wasm_frame_push(wctx *t, const wcallobj *f, const wslot *ret_pc) {
  uint64_t *fb_ = (t)->sp - f->nparams;
  if ((size_t)(fb_ + f->nparams + f->nlocals_extra + f->maxstack) >
      (size_t)(t)->sp_end)
    return WTRAP_EXHAUSTED_STACK;
  if ((t)->fp + 1 >= (int32_t)(t)->fp_max)
    return WTRAP_EXHAUSTED_CALLS;
  for (uint32_t i_ = f->nparams; i_ < f->nparams + f->nlocals_extra; i_++)
    fb_[i_] = 0;
  (t)->fp++;
  (t)->frames[(t)->fp].ret_pc = ret_pc;
  (t)->frames[(t)->fp].ret_sp = fb_;
  (t)->frames[(t)->fp].caller_fb = (t)->fb;
  (t)->fb = fb_;
  (t)->sp = fb_ + f->nparams + f->nlocals_extra;
  return 0;
}

#define CALL_BODY(t, tgt)                                                      \
  do {                                                                         \
    const wcallobj *f_ = (tgt);                                                \
    int tr_ = wasm_frame_push((t), f_, pc->next);                              \
    if (tr_) {                                                                 \
      (t)->trap = tr_;                                                         \
      GO((t), &trap_slot);                                                     \
    }                                                                          \
    GO((t), f_->entry);                                                        \
  } while (0)

XHANDLER(op_call) { CALL_BODY(t, (const wcallobj *)pc->aux); }

/* call_indirect matches the callee's type STRUCTURALLY, not by typeidx:
 * modules may declare duplicate, identical func types. */
static int wfunctype_eq(const wfunctype *a, const wfunctype *b) {
  if (a->nparams != b->nparams || a->nresults != b->nresults)
    return 0;
  return !memcmp(a->params, b->params, a->nparams) &&
         !memcmp(a->results, b->results, a->nresults);
}

/* pop the table index and resolve/check the callee; NULL = t->trap set
 * (shared with the JIT's call_indirect sequence) */
const wcallobj *wasm_call_indirect_resolve(wctx *t, uint32_t tableidx,
                                           uint32_t typeidx) {
  const struct wtab *tb = &t->inst->tabs[tableidx];
  uint32_t idx = (uint32_t)*--t->sp;
  if (idx >= tb->len) {
    t->trap = WTRAP_OOB_TABLE;
    return NULL;
  }
  const wcallobj *tgt = tb->slots[idx];
  if (!tgt) {
    t->trap = WTRAP_UNINIT_ELEM;
    return NULL;
  }
  if (!wfunctype_eq(&t->inst->m->types[tgt->typeidx],
                    &t->inst->m->types[typeidx])) {
    t->trap = WTRAP_BAD_TYPE;
    return NULL;
  }
  return tgt;
}

XHANDLER(op_call_indirect) {
  const wcallobj *tgt = wasm_call_indirect_resolve(t, pc->a, pc->c);
  if (!tgt)
    GO(t, &trap_slot);
  CALL_BODY(t, tgt);
}

HANDLER(op_host_thunk) {
  const whost *h = (const whost *)pc->aux;
  const wfunctype *ft = &t->inst->m->types[h->typeidx];
  wasm_val pv[WHOST_MAX_SIG], rv[WHOST_MAX_SIG];
  if (ft->nparams > WHOST_MAX_SIG || ft->nresults > WHOST_MAX_SIG)
    TRAP(t, WTRAP_INTERNAL);
  for (uint32_t i = 0; i < ft->nparams; i++)
    slot_to_val(ft->params[i], t->sp[(int32_t)i - (int32_t)ft->nparams],
                &pv[i]);
  h->fn(h->ctx, t, pv, ft->nparams, rv, ft->nresults);
  if (t->stop)
    GO(t, &finish_slot);
  struct wctx::wframe *fr = &t->frames[t->fp];
  for (uint32_t i = 0; i < ft->nresults; i++)
    fr->ret_sp[i] = val_to_slot(ft->results[i], &rv[i]);
  t->sp = fr->ret_sp + ft->nresults;
  t->fb = fr->caller_fb;
  if (t->fp == 0)
    GO(t, &finish_slot);
  t->fp--;
  GO(t, fr->ret_pc);
}

/* ------------------------------------------------- JIT interop (see jit.c)
 * A jit-compiled function is entered through a thunk slot exactly
 * like an interpreted one: CALL_BODY pushes the frame and GOes here.
 * op_jit_enter runs the compiled code in nested C frames (the
 * interpreter's musttail chain above stays intact); the callee's
 * epilogue restores the frame state via wasm_ret_move, so the caller
 * just continues at its ret_pc. Traps/stops unwind with a plain
 * return through the remaining chain. */
XHANDLER(op_jit_enter) {
  const wcallobj *cb = (const wcallobj *)pc->aux;
  const struct wctx::wframe *fr = &t->frames[t->fp];
  wj_run(t, cb); /* returns with results placed + frame popped */
  if (t->trap || t->stop)
    GO(t, t->trap ? &trap_slot : &finish_slot);
  GO(t, fr->ret_pc);
}
/* the slot a JIT-side helper call "returns" to: reached via the
 * callee handler's GO(pc->next), its plain return unwinds the single
 * C call frame back into the jit code. */
XHANDLER(op_wj_resume) {
  (void)t;
  (void)pc;
  return;
}
static const wslot wj_resume_slot = {.fn = op_wj_resume,
                                     .next = NULL,
                                     .aux = NULL,
                                     .a = 0,
                                     .b = 0,
                                     .c = 0,
                                     .d = 0};
const wslot *wasm_jit_resume_slot(void) { return &wj_resume_slot; }

/* load effective address: PEEK the address at sp[-1] (load handlers
 * replace it in place with the loaded value — net stack effect 0).
 * Per spec the i32 address is zero-extended and the u32 memarg offset
 * is added in 64 bits — no 32-bit wrap (0xffffffff + 1 traps). */
#define MEM_EA(t, pc, n)                                                       \
  uint64_t ea_ = (uint64_t)(uint32_t)t->sp[-1] + pc->a;                        \
  if (ea_ + (n) > t->mem_bytes)                                                \
  TRAP(t, WTRAP_OOB_MEMORY)

HANDLER(op_i32_load) {
  MEM_EA(t, pc, 4);
  t->sp[-1] = ld32(t->mem + ea_);
  NEXT;
}
HANDLER(op_i64_load) {
  MEM_EA(t, pc, 8);
  t->sp[-1] = ld64(t->mem + ea_);
  NEXT;
}
HANDLER(op_f32_load) {
  MEM_EA(t, pc, 4);
  t->sp[-1] = ld32(t->mem + ea_);
  NEXT;
}
HANDLER(op_f64_load) {
  MEM_EA(t, pc, 8);
  t->sp[-1] = ld64(t->mem + ea_);
  NEXT;
}
HANDLER(op_i32_load8_s) {
  MEM_EA(t, pc, 1);
  t->sp[-1] = (uint32_t)(int32_t)(int8_t)t->mem[ea_];
  NEXT;
}
HANDLER(op_i32_load8_u) {
  MEM_EA(t, pc, 1);
  t->sp[-1] = t->mem[ea_];
  NEXT;
}
HANDLER(op_i32_load16_s) {
  MEM_EA(t, pc, 2);
  t->sp[-1] = (uint32_t)(int32_t)(int16_t)ld16(t->mem + ea_);
  NEXT;
}
HANDLER(op_i32_load16_u) {
  MEM_EA(t, pc, 2);
  t->sp[-1] = ld16(t->mem + ea_);
  NEXT;
}
HANDLER(op_i64_load8_s) {
  MEM_EA(t, pc, 1);
  t->sp[-1] = (uint64_t)(int64_t)(int8_t)t->mem[ea_];
  NEXT;
}
HANDLER(op_i64_load8_u) {
  MEM_EA(t, pc, 1);
  t->sp[-1] = t->mem[ea_];
  NEXT;
}
HANDLER(op_i64_load16_s) {
  MEM_EA(t, pc, 2);
  t->sp[-1] = (uint64_t)(int64_t)(int16_t)ld16(t->mem + ea_);
  NEXT;
}
HANDLER(op_i64_load16_u) {
  MEM_EA(t, pc, 2);
  t->sp[-1] = ld16(t->mem + ea_);
  NEXT;
}
HANDLER(op_i64_load32_s) {
  MEM_EA(t, pc, 4);
  t->sp[-1] = (uint64_t)(int64_t)(int32_t)ld32(t->mem + ea_);
  NEXT;
}
HANDLER(op_i64_load32_u) {
  MEM_EA(t, pc, 4);
  t->sp[-1] = ld32(t->mem + ea_);
  NEXT;
}

#define STOREH(nm, n, stx)                                                     \
  HANDLER(nm) {                                                                \
    uint64_t v_ = t->sp[-1];                                                   \
    /* spec effective address: zero-extended i32 + u32 offset,                 \
     * added in 64 bits (no 32-bit wrap) */                                    \
    uint64_t ea_ = (uint64_t)(uint32_t)t->sp[-2] + pc->a;                      \
    t->sp -= 2;                                                                \
    if (ea_ + (n) > t->mem_bytes)                                              \
      TRAP(t, WTRAP_OOB_MEMORY);                                               \
    stx(t->mem + ea_, v_);                                                     \
    (void)v_;                                                                  \
    NEXT;                                                                      \
  }

STOREH(op_i32_store, 4, st32)
STOREH(op_i64_store, 8, st64)
STOREH(op_f32_store, 4, st32)
STOREH(op_f64_store, 8, st64)
STOREH(op_i32_store8, 1, st8)
STOREH(op_i32_store16, 2, st16)
STOREH(op_i64_store8, 1, st8)
STOREH(op_i64_store16, 2, st16)
STOREH(op_i64_store32, 4, st32)

XHANDLER(op_memory_size) {
  (void)pc;
  *t->sp++ = t->mem_bytes / 65536;
  NEXT;
}
XHANDLER(op_memory_grow) {
  uint32_t n = (uint32_t)*--t->sp;
  uint32_t old = t->mem_bytes / 65536;
  int r = wasm_instance_mem_grow(t->inst, n);
  *t->sp++ = r ? 0xffffffffu : old;
  NEXT;
}
XHANDLER(op_memory_copy) {
  uint64_t len = t->sp[-1], s = t->sp[-2], d = t->sp[-3];
  t->sp -= 3;
  if (d + len > t->mem_bytes || s + len > t->mem_bytes)
    TRAP(t, WTRAP_OOB_MEMORY);
  memmove(t->mem + d, t->mem + s, len);
  NEXT;
}
XHANDLER(op_memory_fill) {
  uint64_t len = t->sp[-1];
  uint64_t v = t->sp[-2], d = t->sp[-3];
  t->sp -= 3;
  if (d + len > t->mem_bytes)
    TRAP(t, WTRAP_OOB_MEMORY);
  memset(t->mem + d, (int)(uint8_t)v, len);
  NEXT;
}
XHANDLER(op_memory_init) {
  uint64_t len = t->sp[-1], s = t->sp[-2], d = t->sp[-3];
  const wdata *seg = &t->inst->m->datas[pc->a];
  uint64_t seglen = t->inst->data_dropped[pc->a] ? 0 : seg->len;
  t->sp -= 3;
  if (d + len > t->mem_bytes || s + len > seglen)
    TRAP(t, WTRAP_OOB_MEMORY);
  memcpy(t->mem + d, seg->data + s, len);
  NEXT;
}
XHANDLER(op_data_drop) {
  t->inst->data_dropped[pc->a] = 1;
  NEXT;
}

/* -------------------------------------------------------------- numeric */

I32UNH(op_i32_eqz, a == 0)
I32CMPH(op_i32_eq, a == b)
I32CMPH(op_i32_ne, a != b)
I32CMPH(op_i32_lt_s, (int32_t)a < (int32_t)b)
I32CMPH(op_i32_lt_u, a < b)
I32CMPH(op_i32_gt_s, (int32_t)a > (int32_t)b)
I32CMPH(op_i32_gt_u, a > b)
I32CMPH(op_i32_le_s, (int32_t)a <= (int32_t)b)
I32CMPH(op_i32_le_u, a <= b)
I32CMPH(op_i32_ge_s, (int32_t)a >= (int32_t)b)
I32CMPH(op_i32_ge_u, a >= b)

I64UNH(op_i64_eqz, a == 0)
I64CMPH(op_i64_eq, a == b)
I64CMPH(op_i64_ne, a != b)
I64CMPH(op_i64_lt_s, (int64_t)a < (int64_t)b)
I64CMPH(op_i64_lt_u, a < b)
I64CMPH(op_i64_gt_s, (int64_t)a > (int64_t)b)
I64CMPH(op_i64_gt_u, a > b)
I64CMPH(op_i64_le_s, (int64_t)a <= (int64_t)b)
I64CMPH(op_i64_le_u, a <= b)
I64CMPH(op_i64_ge_s, (int64_t)a >= (int64_t)b)
I64CMPH(op_i64_ge_u, a >= b)

F32CMPH(op_f32_eq, a == b)
F32CMPH(op_f32_ne, a != b)
F32CMPH(op_f32_lt, a < b)
F32CMPH(op_f32_gt, a > b)
F32CMPH(op_f32_le, a <= b)
F32CMPH(op_f32_ge, a >= b)
F64CMPH(op_f64_eq, a == b)
F64CMPH(op_f64_ne, a != b)
F64CMPH(op_f64_lt, a < b)
F64CMPH(op_f64_gt, a > b)
F64CMPH(op_f64_le, a <= b)
F64CMPH(op_f64_ge, a >= b)

I32UNH(op_i32_clz, a ? (uint32_t)__builtin_clz(a) : 32)
I32UNH(op_i32_ctz, a ? (uint32_t)__builtin_ctz(a) : 32)
#undef HANDLER
#define HANDLER XHANDLER
I32UNH(op_i32_popcnt, (uint32_t)__builtin_popcount(a))
#undef HANDLER
#define HANDLER(name) static void name(wctx *t, const wslot *pc)
I32BINH(op_i32_add, a + b)
I32BINH(op_i32_sub, a - b)
I32BINH(op_i32_mul, a *b)
HANDLER(op_i32_div_s) {
  int32_t b = (int32_t)t->sp[-1], a = (int32_t)t->sp[-2];
  (void)pc;
  t->sp--;
  if (b == 0 || (a == INT32_MIN && b == -1))
    TRAP(t, b == 0 ? WTRAP_DIV_ZERO : WTRAP_INT_OVERFLOW);
  t->sp[-1] = (uint32_t)(a / b);
  NEXT;
}
HANDLER(op_i32_div_u) {
  uint32_t b = (uint32_t)t->sp[-1], a = (uint32_t)t->sp[-2];
  (void)pc;
  t->sp--;
  if (b == 0)
    TRAP(t, WTRAP_DIV_ZERO);
  t->sp[-1] = a / b;
  NEXT;
}
HANDLER(op_i32_rem_s) {
  int32_t b = (int32_t)t->sp[-1], a = (int32_t)t->sp[-2];
  (void)pc;
  t->sp--;
  if (b == 0)
    TRAP(t, WTRAP_DIV_ZERO);
  t->sp[-1] = (uint32_t)(a % b);
  NEXT;
}
HANDLER(op_i32_rem_u) {
  uint32_t b = (uint32_t)t->sp[-1], a = (uint32_t)t->sp[-2];
  (void)pc;
  t->sp--;
  if (b == 0)
    TRAP(t, WTRAP_DIV_ZERO);
  t->sp[-1] = a % b;
  NEXT;
}
I32BINH(op_i32_and, a &b)
I32BINH(op_i32_or, a | b)
I32BINH(op_i32_xor, a ^ b)
I32BINH(op_i32_shl, a << (b & 31))
I32BINH(op_i32_shr_s, (uint32_t)((int32_t)a >> (b & 31)))
I32BINH(op_i32_shr_u, a >> (b & 31))
I32BINH(op_i32_rotl, (a << (b & 31)) | (a >> ((32 - b) & 31)))
I32BINH(op_i32_rotr, (a >> (b & 31)) | (a << ((32 - b) & 31)))

I64UNH(op_i64_clz, a ? (uint64_t)__builtin_clzll(a) : 64)
I64UNH(op_i64_ctz, a ? (uint64_t)__builtin_ctzll(a) : 64)
#undef HANDLER
#define HANDLER XHANDLER
I64UNH(op_i64_popcnt, (uint64_t)__builtin_popcountll(a))
#undef HANDLER
#define HANDLER(name) static void name(wctx *t, const wslot *pc)
I64BINH(op_i64_add, a + b)
I64BINH(op_i64_sub, a - b)
I64BINH(op_i64_mul, a *b)
HANDLER(op_i64_div_s) {
  int64_t b = (int64_t)t->sp[-1], a = (int64_t)t->sp[-2];
  (void)pc;
  t->sp--;
  if (b == 0 || (a == INT64_MIN && b == -1))
    TRAP(t, b == 0 ? WTRAP_DIV_ZERO : WTRAP_INT_OVERFLOW);
  t->sp[-1] = (uint64_t)(a / b);
  NEXT;
}
HANDLER(op_i64_div_u) {
  uint64_t b = t->sp[-1], a = t->sp[-2];
  (void)pc;
  t->sp--;
  if (b == 0)
    TRAP(t, WTRAP_DIV_ZERO);
  t->sp[-1] = a / b;
  NEXT;
}
HANDLER(op_i64_rem_s) {
  int64_t b = (int64_t)t->sp[-1], a = (int64_t)t->sp[-2];
  (void)pc;
  t->sp--;
  if (b == 0)
    TRAP(t, WTRAP_DIV_ZERO);
  t->sp[-1] = (uint64_t)(a % b);
  NEXT;
}
HANDLER(op_i64_rem_u) {
  uint64_t b = t->sp[-1], a = t->sp[-2];
  (void)pc;
  t->sp--;
  if (b == 0)
    TRAP(t, WTRAP_DIV_ZERO);
  t->sp[-1] = a % b;
  NEXT;
}
I64BINH(op_i64_and, a &b)
I64BINH(op_i64_or, a | b)
I64BINH(op_i64_xor, a ^ b)
I64BINH(op_i64_shl, a << (b & 63))
I64BINH(op_i64_shr_s, (uint64_t)((int64_t)a >> (b & 63)))
I64BINH(op_i64_shr_u, a >> (b & 63))
I64BINH(op_i64_rotl, (a << (b & 63)) | (a >> ((64 - b) & 63)))
I64BINH(op_i64_rotr, (a >> (b & 63)) | (a << ((64 - b) & 63)))

F32SIGNH(op_f32_abs, __builtin_fabsf(a))
F32SIGNH(op_f32_neg, -a)
F32UNH(op_f32_ceil, __builtin_ceilf(a))
F32UNH(op_f32_floor, __builtin_floorf(a))
F32UNH(op_f32_trunc, __builtin_truncf(a))
F32UNH(op_f32_nearest, w_nearf(a))
F32UNH(op_f32_sqrt, __builtin_sqrtf(a))
F32BINH(op_f32_add, a + b)
F32BINH(op_f32_sub, a - b)
F32BINH(op_f32_mul, a *b)
F32BINH(op_f32_div, a / b)
#undef HANDLER
#define HANDLER XHANDLER
F32BINH(op_f32_min, w_minf(a, b))
F32BINH(op_f32_max, w_maxf(a, b))
#undef HANDLER
#define HANDLER(name) static void name(wctx *t, const wslot *pc)
F32SIGNH2(op_f32_copysign, __builtin_copysignf(a, b))
F64SIGNH(op_f64_abs, __builtin_fabs(a))
F64SIGNH(op_f64_neg, -a)
F64UNH(op_f64_ceil, __builtin_ceil(a))
F64UNH(op_f64_floor, __builtin_floor(a))
F64UNH(op_f64_trunc, __builtin_trunc(a))
F64UNH(op_f64_nearest, w_neard(a))
F64UNH(op_f64_sqrt, __builtin_sqrt(a))
F64BINH(op_f64_add, a + b)
F64BINH(op_f64_sub, a - b)
F64BINH(op_f64_mul, a *b)
F64BINH(op_f64_div, a / b)
#undef HANDLER
#define HANDLER XHANDLER
F64BINH(op_f64_min, w_mind(a, b))
F64BINH(op_f64_max, w_maxd(a, b))
#undef HANDLER
#define HANDLER(name) static void name(wctx *t, const wslot *pc)
F64SIGNH2(op_f64_copysign, __builtin_copysign(a, b))

HANDLER(op_i32_wrap_i64) {
  (void)pc;
  t->sp[-1] = (uint32_t)t->sp[-1];
  NEXT;
}
#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i32_trunc_f32_s) {
  float x = f32_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    TRAP(t, WTRAP_BAD_CONV);
  if (x < -2147483648.0f || x >= 2147483648.0f)
    TRAP(t, WTRAP_INT_OVERFLOW);
  t->sp[-1] = (uint32_t)(int32_t)x;
  NEXT;
}
#else
#define op_i32_trunc_f32_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i32_trunc_f32_u) {
  float x = f32_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    TRAP(t, WTRAP_BAD_CONV);
  if (x <= -1.0f || x >= 4294967296.0f)
    TRAP(t, WTRAP_INT_OVERFLOW);
  t->sp[-1] = (uint32_t)x;
  NEXT;
}
#else
#define op_i32_trunc_f32_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i32_trunc_f64_s) {
  double x = f64_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    TRAP(t, WTRAP_BAD_CONV);
  /* trunc toward zero: (-2147483649, -2147483648) truncates to INT32_MIN */
  if (x <= -2147483649.0 || x >= 2147483648.0)
    TRAP(t, WTRAP_INT_OVERFLOW);
  t->sp[-1] = (uint32_t)(int32_t)x;
  NEXT;
}
#else
#define op_i32_trunc_f64_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i32_trunc_f64_u) {
  double x = f64_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    TRAP(t, WTRAP_BAD_CONV);
  if (x <= -1.0 || x >= 4294967296.0)
    TRAP(t, WTRAP_INT_OVERFLOW);
  t->sp[-1] = (uint32_t)x;
  NEXT;
}
#else
#define op_i32_trunc_f64_u op_float_stub
#endif

HANDLER(op_i64_extend_i32_s) {
  (void)pc;
  t->sp[-1] = (uint64_t)(int64_t)(int32_t)t->sp[-1];
  NEXT;
}
HANDLER(op_i64_extend_i32_u) {
  (void)pc;
  t->sp[-1] = (uint64_t)(uint32_t)t->sp[-1];
  NEXT;
}
#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i64_trunc_f32_s) {
  float x = f32_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    TRAP(t, WTRAP_BAD_CONV);
  if (x < -9223372036854775808.0f || x >= 9223372036854775808.0f)
    TRAP(t, WTRAP_INT_OVERFLOW);
  t->sp[-1] = (uint64_t)(int64_t)x;
  NEXT;
}
#else
#define op_i64_trunc_f32_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i64_trunc_f32_u) {
  float x = f32_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    TRAP(t, WTRAP_BAD_CONV);
  if (x <= -1.0f || x >= 18446744073709551616.0f)
    TRAP(t, WTRAP_INT_OVERFLOW);
  if (x >= 9223372036854775808.0f)
    x -= 9223372036854775808.0f,
        t->sp[-1] = (uint64_t)(int64_t)x + 0x8000000000000000ull;
  else
    t->sp[-1] = (uint64_t)(int64_t)x;
  NEXT;
}
#else
#define op_i64_trunc_f32_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i64_trunc_f64_s) {
  double x = f64_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    TRAP(t, WTRAP_BAD_CONV);
  if (x < -9223372036854775808.0 || x >= 9223372036854775808.0)
    TRAP(t, WTRAP_INT_OVERFLOW);
  t->sp[-1] = (uint64_t)(int64_t)x;
  NEXT;
}
#else
#define op_i64_trunc_f64_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i64_trunc_f64_u) {
  double x = f64_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    TRAP(t, WTRAP_BAD_CONV);
  if (x <= -1.0 || x >= 18446744073709551616.0)
    TRAP(t, WTRAP_INT_OVERFLOW);
  if (x >= 9223372036854775808.0) {
    x -= 9223372036854775808.0;
    t->sp[-1] = (uint64_t)(int64_t)x + 0x8000000000000000ull;
  } else
    t->sp[-1] = (uint64_t)(int64_t)x;
  NEXT;
}
#else
#define op_i64_trunc_f64_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f32_convert_i32_s) {
  (void)pc;
  t->sp[-1] = f32_bits(f32_canon((float)(int32_t)t->sp[-1]));
  NEXT;
}
#else
#define op_f32_convert_i32_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f32_convert_i32_u) {
  (void)pc;
  t->sp[-1] = f32_bits(f32_canon((float)(uint32_t)t->sp[-1]));
  NEXT;
}
#else
#define op_f32_convert_i32_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f32_convert_i64_s) {
  (void)pc;
  t->sp[-1] = f32_bits(f32_canon((float)(int64_t)t->sp[-1]));
  NEXT;
}
#else
#define op_f32_convert_i64_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f32_convert_i64_u) {
  (void)pc;
  t->sp[-1] = f32_bits(f32_canon((float)(uint64_t)t->sp[-1]));
  NEXT;
}
#else
#define op_f32_convert_i64_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f32_demote_f64) {
  (void)pc;
  t->sp[-1] = f32_bits(f32_canon((float)f64_of(t->sp[-1])));
  NEXT;
}
#else
#define op_f32_demote_f64 op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f64_convert_i32_s) {
  (void)pc;
  t->sp[-1] = f64_bits(f64_canon((double)(int32_t)t->sp[-1]));
  NEXT;
}
#else
#define op_f64_convert_i32_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f64_convert_i32_u) {
  (void)pc;
  t->sp[-1] = f64_bits(f64_canon((double)(uint32_t)t->sp[-1]));
  NEXT;
}
#else
#define op_f64_convert_i32_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f64_convert_i64_s) {
  (void)pc;
  t->sp[-1] = f64_bits(f64_canon((double)(int64_t)t->sp[-1]));
  NEXT;
}
#else
#define op_f64_convert_i64_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f64_convert_i64_u) {
  (void)pc;
  t->sp[-1] = f64_bits(f64_canon((double)(uint64_t)t->sp[-1]));
  NEXT;
}
#else
#define op_f64_convert_i64_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_f64_promote_f32) {
  (void)pc;
  t->sp[-1] = f64_bits(f64_canon((double)f32_of(t->sp[-1])));
  NEXT;
}
#else
#define op_f64_promote_f32 op_float_stub
#endif

I32UNH(op_i32_extend8_s, (uint32_t)(int32_t)(int8_t)a)
I32UNH(op_i32_extend16_s, (uint32_t)(int32_t)(int16_t)a)
I64UNH(op_i64_extend8_s, (uint64_t)(int64_t)(int8_t)a)
I64UNH(op_i64_extend16_s, (uint64_t)(int64_t)(int16_t)a)
I64UNH(op_i64_extend32_s, (uint64_t)(int64_t)(int32_t)a)

/* saturating truncations: NaN -> 0, clamp on overflow */
#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i32_trunc_sat_f32_s) {
  float x = f32_of(t->sp[-1]);
  (void)pc;
  t->sp[-1] = (uint32_t)(x != x               ? 0
                         : x < -2147483648.0f ? INT32_MIN
                         : x >= 2147483648.0f ? INT32_MAX
                                              : (int32_t)x);
  NEXT;
}
#else
#define op_i32_trunc_sat_f32_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i32_trunc_sat_f32_u) {
  float x = f32_of(t->sp[-1]);
  (void)pc;
  t->sp[-1] = (uint32_t)(x != x               ? 0
                         : x <= -1.0f         ? 0
                         : x >= 4294967296.0f ? UINT32_MAX
                                              : (uint32_t)x);
  NEXT;
}
#else
#define op_i32_trunc_sat_f32_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i32_trunc_sat_f64_s) {
  double x = f64_of(t->sp[-1]);
  (void)pc;
  t->sp[-1] = (uint32_t)(x != x              ? 0
                         : x < -2147483648.0 ? INT32_MIN
                         : x >= 2147483648.0 ? INT32_MAX
                                             : (int32_t)x);
  NEXT;
}
#else
#define op_i32_trunc_sat_f64_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i32_trunc_sat_f64_u) {
  double x = f64_of(t->sp[-1]);
  (void)pc;
  t->sp[-1] = (uint32_t)(x != x              ? 0
                         : x <= -1.0         ? 0
                         : x >= 4294967296.0 ? UINT32_MAX
                                             : (uint32_t)x);
  NEXT;
}
#else
#define op_i32_trunc_sat_f64_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i64_trunc_sat_f32_s) {
  float x = f32_of(t->sp[-1]);
  (void)pc;
  t->sp[-1] = (uint64_t)(x != x                        ? 0
                         : x < -9223372036854775808.0f ? INT64_MIN
                         : x >= 9223372036854775808.0f ? INT64_MAX
                                                       : (int64_t)x);
  NEXT;
}
#else
#define op_i64_trunc_sat_f32_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i64_trunc_sat_f32_u) {
  float x = f32_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    t->sp[-1] = 0;
  else if (x <= -1.0f)
    t->sp[-1] = 0;
  else if (x >= 18446744073709551616.0f)
    t->sp[-1] = UINT64_MAX;
  else if (x >= 9223372036854775808.0f) {
    x -= 9223372036854775808.0f;
    t->sp[-1] = (uint64_t)(int64_t)x + 0x8000000000000000ull;
  } else
    t->sp[-1] = (uint64_t)(int64_t)x;
  NEXT;
}
#else
#define op_i64_trunc_sat_f32_u op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i64_trunc_sat_f64_s) {
  double x = f64_of(t->sp[-1]);
  (void)pc;
  t->sp[-1] = (uint64_t)(x != x                       ? 0
                         : x < -9223372036854775808.0 ? INT64_MIN
                         : x >= 9223372036854775808.0 ? INT64_MAX
                                                      : (int64_t)x);
  NEXT;
}
#else
#define op_i64_trunc_sat_f64_s op_float_stub
#endif

#ifndef MOOSK_WASM_NOFP
XHANDLER(op_i64_trunc_sat_f64_u) {
  double x = f64_of(t->sp[-1]);
  (void)pc;
  if (x != x)
    t->sp[-1] = 0;
  else if (x <= -1.0)
    t->sp[-1] = 0;
  else if (x >= 18446744073709551616.0)
    t->sp[-1] = UINT64_MAX;
  else if (x >= 9223372036854775808.0) {
    x -= 9223372036854775808.0;
    t->sp[-1] = (uint64_t)(int64_t)x + 0x8000000000000000ull;
  } else
    t->sp[-1] = (uint64_t)(int64_t)x;
  NEXT;
}
#else
#define op_i64_trunc_sat_f64_u op_float_stub
#endif

/* NOTE: WOP_*_REINTERPRET ops need no handler: i32/f32 (and i64/f64) share
 * the slot representation; the compiler emits nothing for them. */

/* ================================================================ compile
 * Two deterministic passes over the validated body: pass 1 counts
 * slots/br-table targets, pass 2 emits. Branch targets not yet known
 * (block ends) are recorded in per-block patch lists. */

enum { CB_BLOCK, CB_LOOP, CB_IF, CB_FUNC };

typedef struct {
  int kind;
  uint32_t height;     /* operand height BELOW block params (rel. to
                        * the operand base, for compile-time h) */
  uint32_t abs_height; /* same, but relative to t->fb (locals base):
                        * what runtime branch slots store */
  uint32_t parity;     /* block params */
  uint32_t arity;      /* loop: params; block/if/func: results
                        * (branch arity) */
  uint32_t end_arity;  /* results: fallthrough height at block end
                        * (loops carry params around, but END with
                        * their results) */
  uint32_t entry_slot; /* loop body start */
  uint32_t brs;        /* pending op_br/op_br_if slots (idx+1), via slot->c */
  uint32_t tbrs;       /* pending br_table targets (idx+1), via tlink */
  wslot *if_slot;
  int else_patched;
} cblk;

typedef struct {
  const wasm_module *m;
  wasm_instance *in;
  int emit;
  uint32_t lo; /* nparams + nlocals_extra: locals-base offset */
  wslot *slots;
  uint32_t ns;
  wtarget *targets;
  uint32_t *tlink;
  uint32_t nt;
  uint8_t *ops;
  uint32_t *heights; /* operand height at each slot (jit) */
  uint8_t *reach;    /* slot reachable? (jit skips dead code) */
  uint32_t h, maxh;
  int live;
  cblk *blk; /* heap: 256 frames are too big for 16 KiB kernel stacks */
  int nblk;
  uint32_t func_end; /* slot idx of the final op_ret */
  char *err;
  size_t errsz;
} cstate;

static void cserr(cstate *cs, const char *msg) {
  if (cs->err) {
    size_t i = 0;
    while (msg[i] && i + 1 < cs->errsz) {
      cs->err[i] = msg[i];
      i++;
    }
    cs->err[i] = 0;
  }
}

static wslot *cemit(cstate *cs, void (*fn)(wctx *, const wslot *), uint8_t op) {
  wslot *s;
  if (!cs->emit) {
    cs->ns++;
    return NULL;
  }
  if (cs->ns >= (1u << 28)) { /* compile-side cap */
    cserr(cs, "function too large");
    return NULL;
  }
  cs->heights[cs->ns] = cs->h; /* execution-time operand height */
  cs->reach[cs->ns] = (uint8_t)!!cs->live;
  s = &cs->slots[cs->ns];
  *s = (wslot){
      .fn = fn, .next = s + 1, .aux = NULL, .a = 0, .b = 0, .c = 0, .d = 0};
  cs->ops[cs->ns] = op;
  cs->ns++;
  return s;
}

/* blocktype: nparams/nresults (valtype or typeidx) */
static int rd_bt(cstate *cs, wcur *c, uint32_t *nparams, uint32_t *nresults) {
  int64_t bt;
  if (c->p >= c->end) {
    cserr(cs, "unexpected end");
    return -1;
  }
  if (*c->p == WBT_EMPTY) {
    c->p++;
    *nparams = 0;
    *nresults = 0;
    return 0;
  }
  if (wt_is_num(*c->p) || wt_is_ref(*c->p)) {
    c->p++;
    *nparams = 0;
    *nresults = 1;
    return 0;
  }
  if (w_s64(c, &bt)) {
    cserr(cs, "malformed block type");
    return -1;
  }
  if (bt < 0 || (uint64_t)bt >= cs->m->ntypes) {
    cserr(cs, "unknown type");
    return -1;
  }
  *nparams = cs->m->types[bt].nparams;
  *nresults = cs->m->types[bt].nresults;
  return 0;
}

/* branch target for depth: sets slot fields now, or links for later patch */
static int set_br_target(cstate *cs, cblk *b, wslot *s, wtarget *tgt) {
  if (b->kind == CB_LOOP) {
    if (s) {
      s->aux = &cs->slots[b->entry_slot];
      s->a = b->abs_height;
      s->b = b->arity;
    }
    if (tgt) {
      tgt->pc = &cs->slots[b->entry_slot];
      tgt->height = b->abs_height;
      tgt->arity = b->arity;
    }
    return 0;
  }
  if (b->kind == CB_FUNC) {
    /* jump to the function's final op_ret slot; the values
     * stay where they are (op_ret reads the top n). br_if
     * keeps its own handler (condition pop) */
    if (s) {
      s->fn = s->fn == op_br_if ? op_br_if_ret : op_br_ret;
      s->aux = &cs->slots[cs->func_end];
      s->a = 0;
      s->b = 0;
    }
    if (tgt) {
      tgt->pc = &cs->slots[cs->func_end];
      tgt->height = 0;
      tgt->arity = 0;
      tgt->keep = 1;
    }
    return 0;
  }
  /* block/if: patch at end */
  if (s) {
    s->a = b->abs_height;
    s->b = b->arity;
    s->c = b->brs;   /* link (idx+1) */
    b->brs = cs->ns; /* this slot's index (1-based value) */
  }
  if (tgt) {
    tgt->height = b->abs_height;
    tgt->arity = b->arity;
    if (cs->emit) {
      cs->tlink[tgt - cs->targets] = b->tbrs;
      b->tbrs = (uint32_t)(tgt - cs->targets) + 1;
    }
  }
  return 0;
}

static int compile_walk(cstate *cs, const wfunc *f, uint32_t typeidx,
                        uint32_t *out_extra) {
  const wasm_module *m = cs->m;
  const wfunctype *ft = &m->types[typeidx];
  uint32_t nresults = ft->nresults;
  wcur c = {f->code, f->code + f->code_len};
  wcur lc = {f->locals, f->locals + f->locals_len};
  uint32_t nloc, extra = 0;

  cs->h = 0;
  cs->maxh = 0;
  cs->live = 1;
  cs->ns = 0;
  cs->nt = 0;
  cs->nblk = 1;
  cs->blk[0] = (cblk){.kind = CB_FUNC,
                      .height = 0,
                      .abs_height = 0,
                      .parity = 0,
                      .arity = nresults,
                      .end_arity = nresults,
                      .entry_slot = 0,
                      .brs = 0,
                      .tbrs = 0,
                      .if_slot = 0,
                      .else_patched = 0};

  if (w_u32(&lc, &nloc)) {
    cserr(cs, "unexpected end");
    return -1;
  }
  for (uint32_t j = 0; j < nloc; j++) {
    uint32_t cnt;
    uint8_t vt;
    if (w_u32(&lc, &cnt) || w_valtype(&lc, &vt)) {
      cserr(cs, "unexpected end");
      return -1;
    }
    extra += cnt;
  }
  *out_extra = extra;
  /* operand-stack heights are recorded relative to the locals base
   * fb (params + extra locals live at fb[0 .. lo)) — must be set
   * AFTER extra is known, before any block records abs_height */
  cs->lo = ft->nparams + extra;

  for (;;) {
    uint8_t op;
    if (c.p >= c.end) {
      cserr(cs, "unexpected end");
      return -1;
    }
    op = *c.p++;

    if (op == WOP_PREFIX_FC) {
      uint32_t sub, u, u2;
      if (w_u32(&c, &sub)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      switch (sub) {
      case WFC_I32_TRUNC_SAT_F32_S:
        cemit(cs, op_i32_trunc_sat_f32_s, op);
        break;
      case WFC_I32_TRUNC_SAT_F32_U:
        cemit(cs, op_i32_trunc_sat_f32_u, op);
        break;
      case WFC_I32_TRUNC_SAT_F64_S:
        cemit(cs, op_i32_trunc_sat_f64_s, op);
        break;
      case WFC_I32_TRUNC_SAT_F64_U:
        cemit(cs, op_i32_trunc_sat_f64_u, op);
        break;
      case WFC_I64_TRUNC_SAT_F32_S:
        cemit(cs, op_i64_trunc_sat_f32_s, op);
        break;
      case WFC_I64_TRUNC_SAT_F32_U:
        cemit(cs, op_i64_trunc_sat_f32_u, op);
        break;
      case WFC_I64_TRUNC_SAT_F64_S:
        cemit(cs, op_i64_trunc_sat_f64_s, op);
        break;
      case WFC_I64_TRUNC_SAT_F64_U:
        cemit(cs, op_i64_trunc_sat_f64_u, op);
        break;
      case WFC_MEMORY_INIT: {
        wslot *s;
        if (w_u32(&c, &u) || w_u32(&c, &u2)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        s = cemit(cs, op_memory_init, op);
        if (s)
          s->a = u;
        cs->h -= 3;
        break;
      }
      case WFC_DATA_DROP: {
        wslot *s;
        if (w_u32(&c, &u)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        s = cemit(cs, op_data_drop, op);
        if (s)
          s->a = u;
        break;
      }
      case WFC_MEMORY_COPY:
        if (w_u32(&c, &u) || w_u32(&c, &u2)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        cemit(cs, op_memory_copy, op);
        cs->h -= 3;
        break;
      case WFC_MEMORY_FILL:
        if (w_u32(&c, &u) || w_u32(&c, &u2)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        cemit(cs, op_memory_fill, op);
        cs->h -= 3;
        break;
      case WFC_TABLE_SIZE: {
        wslot *s;
        if (w_u32(&c, &u)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        s = cemit(cs, op_table_size, op);
        if (s)
          s->a = u;
        cs->h += 1;
        if (cs->live && cs->h > cs->maxh)
          cs->maxh = cs->h;
        break;
      }
      case WFC_TABLE_GROW: {
        wslot *s;
        if (w_u32(&c, &u)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        s = cemit(cs, op_table_grow, op);
        if (s)
          s->a = u;
        cs->h -= 1;
        break;
      }
      case WFC_TABLE_FILL: {
        wslot *s;
        if (w_u32(&c, &u)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        s = cemit(cs, op_table_fill, op);
        if (s)
          s->a = u;
        cs->h -= 3;
        break;
      }
      case WFC_TABLE_COPY: { /* dst src */
        wslot *s;
        if (w_u32(&c, &u) || w_u32(&c, &u2)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        s = cemit(cs, op_table_copy, op);
        if (s) {
          s->a = u;
          s->b = u2;
        }
        cs->h -= 3;
        break;
      }
      case WFC_TABLE_INIT: { /* binary order: elemidx, then tableidx */
        wslot *s;
        if (w_u32(&c, &u) || w_u32(&c, &u2)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        s = cemit(cs, op_table_init, op);
        if (s) {
          s->b = u;  /* elemidx */
          s->a = u2; /* tableidx */
        }
        cs->h -= 3;
        break;
      }
      case WFC_ELEM_DROP: {
        wslot *s;
        if (w_u32(&c, &u)) {
          cserr(cs, "unexpected end");
          return -1;
        }
        s = cemit(cs, op_elem_drop, op);
        if (s)
          s->a = u;
        break;
      }
      default:
        cserr(cs, "illegal opcode");
        return -1;
      }
      continue;
    }

    switch (op) {
    case WOP_UNREACHABLE:
      cemit(cs, op_unreachable, op);
      cs->live = 0;
      break;
    case WOP_NOP:
      break;
    case WOP_BLOCK:
    case WOP_LOOP: {
      uint32_t np, nr;
      if (rd_bt(cs, &c, &np, &nr))
        return -1;
      if (cs->nblk == 256) {
        cserr(cs, "too many blocks");
        return -1;
      }
      cs->blk[cs->nblk++] = (cblk){.kind = op == WOP_LOOP ? CB_LOOP : CB_BLOCK,
                                   .height = cs->h - np,
                                   .abs_height = cs->lo + cs->h - np,
                                   .parity = np,
                                   .arity = op == WOP_LOOP ? np : nr,
                                   .end_arity = nr,
                                   .entry_slot = cs->ns,
                                   .brs = 0,
                                   .tbrs = 0,
                                   .if_slot = 0,
                                   .else_patched = 0};
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    case WOP_IF: {
      uint32_t np, nr;
      wslot *s;
      if (rd_bt(cs, &c, &np, &nr))
        return -1;
      s = cemit(cs, op_if, op); /* height still includes the condition:
                                 * op_if pops it at execution time */
      cs->h -= 1;
      if (cs->nblk == 256) {
        cserr(cs, "too many blocks");
        return -1;
      }
      cs->blk[cs->nblk++] = (cblk){.kind = CB_IF,
                                   .height = cs->h - np,
                                   .abs_height = cs->lo + cs->h - np,
                                   .parity = np,
                                   .arity = nr,
                                   .end_arity = nr,
                                   .entry_slot = 0,
                                   .brs = 0,
                                   .tbrs = 0,
                                   .if_slot = s,
                                   .else_patched = 0};
      break;
    }
    case WOP_ELSE: {
      cblk *b = &cs->blk[cs->nblk - 1];
      wslot *s;
      if (b->kind != CB_IF) {
        cserr(cs, "else without if");
        return -1;
      }
      /* the then-branch jumps over the else body to the
       * block end (carrying the block results) */
      s = cemit(cs, op_br, op);
      if (set_br_target(cs, b, s, NULL))
        return -1;
      cs->live = 0;
      if (cs->emit && !b->else_patched) {
        b->if_slot->aux = &cs->slots[cs->ns];
        b->else_patched = 1;
      }
      cs->h = b->height + b->parity;
      cs->live = 1;
      break;
    }
    case WOP_END: {
      cblk b;
      if (cs->nblk == 1) {
        /* function end: final op_ret */
        wslot *s = cemit(cs, op_ret, op);
        if (s)
          s->b = nresults;
        cs->func_end = cs->ns - 1;
        goto done;
      }
      b = cs->blk[--cs->nblk];
      if (cs->emit) {
        if (b.kind == CB_IF && !b.else_patched)
          b.if_slot->aux = &cs->slots[cs->ns];
        /* patch pending branch slots */
        uint32_t link = b.brs;
        while (link) {
          wslot *s = &cs->slots[link - 1];
          s->aux = &cs->slots[cs->ns];
          link = s->c;
          s->c = 0;
        }
        link = b.tbrs;
        while (link) {
          uint32_t k = link - 1;
          cs->targets[k].pc = &cs->slots[cs->ns];
          link = cs->tlink[k];
        }
      }
      cs->h = b.height + b.end_arity;
      cs->live = 1;
      if (cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    case WOP_BR:
    case WOP_BR_IF: {
      uint32_t depth;
      wslot *s;
      if (w_u32(&c, &depth) || depth >= (uint32_t)cs->nblk) {
        cserr(cs, "unknown label");
        return -1;
      }
      s = cemit(cs, op == WOP_BR ? op_br : op_br_if, op); /* height
                               still includes the condition: op_br_if
                               pops it at execution time */
      if (op == WOP_BR_IF)
        cs->h -= 1;
      if (set_br_target(cs, &cs->blk[cs->nblk - 1 - depth], s, NULL))
        return -1;
      if (op == WOP_BR)
        cs->live = 0;
      break;
    }
    case WOP_BR_TABLE: {
      uint32_t n, depth, base;
      wslot *s;
      if (w_u32(&c, &n)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      base = cs->nt;
      cs->nt += n + 1; /* targets + default */
      s = cemit(cs, op_br_table, op);
      if (s) {
        s->aux = &cs->targets[base];
        s->a = n; /* entry [n] = default */
      }
      for (uint32_t i = 0; i <= n; i++) {
        wtarget *tgt = NULL;
        if (w_u32(&c, &depth) || depth >= (uint32_t)cs->nblk) {
          cserr(cs, "unknown label");
          return -1;
        }
        if (cs->emit)
          tgt = &cs->targets[base + i];
        if (set_br_target(cs, &cs->blk[cs->nblk - 1 - depth], NULL, tgt))
          return -1;
      }
      cs->h -= 1;
      cs->live = 0;
      break;
    }
    case WOP_RETURN: {
      wslot *s = cemit(cs, op_ret, op);
      if (s)
        s->b = nresults;
      cs->live = 0;
      break;
    }
    case WOP_CALL: {
      uint32_t fi;
      wslot *s;
      const wfunctype *t2;
      if (w_u32(&c, &fi) || fi >= w_total_funcs(m)) {
        cserr(cs, "unknown function");
        return -1;
      }
      s = cemit(cs, op_call, op);
      if (s)
        s->aux = &cs->in->cbs[fi];
      t2 = &m->types[m->func_types[fi]];
      cs->h += t2->nresults - t2->nparams;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    case WOP_CALL_INDIRECT: {
      uint32_t ty, tbl;
      wslot *s;
      const wfunctype *t2;
      if (w_u32(&c, &ty) || w_u32(&c, &tbl)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op_call_indirect, op);
      if (s) {
        s->c = ty;
        s->a = tbl;
      }
      t2 = &m->types[ty];
      cs->h += t2->nresults - t2->nparams - 1;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    case WOP_DROP:
      cemit(cs, op_drop, op);
      cs->h -= 1;
      break;
    case WOP_SELECT:
    case WOP_SELECT_T: {
      uint32_t k = 0;
      if (op == WOP_SELECT_T) {
        uint32_t n;
        if (w_u32(&c, &n) || n != 1 || w_skip_bytes(&c, 1)) {
          cserr(cs, "unexpected end");
          return -1;
        }
      }
      (void)k;
      cemit(cs, op_select, op);
      cs->h -= 2;
      break;
    }
    case WOP_LOCAL_GET: {
      uint32_t idx;
      wslot *s;
      if (w_u32(&c, &idx)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op_local_get, op);
      if (s)
        s->a = idx;
      cs->h += 1;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    case WOP_LOCAL_SET: {
      uint32_t idx;
      wslot *s;
      if (w_u32(&c, &idx)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op_local_set, op);
      if (s)
        s->a = idx;
      cs->h -= 1;
      break;
    }
    case WOP_LOCAL_TEE: {
      uint32_t idx;
      wslot *s;
      if (w_u32(&c, &idx)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op_local_tee, op);
      if (s)
        s->a = idx;
      break;
    }
    case WOP_GLOBAL_GET:
    case WOP_GLOBAL_SET: {
      uint32_t idx;
      wslot *s;
      if (w_u32(&c, &idx)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op == WOP_GLOBAL_GET ? op_global_get : op_global_set, op);
      if (s)
        s->a = idx;
      if (op == WOP_GLOBAL_GET) {
        cs->h += 1;
        if (cs->live && cs->h > cs->maxh)
          cs->maxh = cs->h;
      } else
        cs->h -= 1;
      break;
    }
    case WOP_I32_CONST: {
      int32_t x;
      wslot *s;
      if (w_s32(&c, &x)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op_i32_const, op);
      if (s)
        s->a = (uint32_t)x;
      cs->h += 1;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    case WOP_I64_CONST: {
      int64_t x;
      wslot *s;
      if (w_s64(&c, &x)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op_i64_const, op);
      if (s) {
        s->a = (uint32_t)(uint64_t)x;
        s->b = (uint32_t)((uint64_t)x >> 32);
      }
      cs->h += 1;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    case WOP_F32_CONST: {
      wslot *s;
      if (w_skip_bytes(&c, 4)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op_i32_const, op);
      if (s) {
        s->a = ld32(c.p - 4); /* raw bits */
      }
      cs->h += 1;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    case WOP_F64_CONST: {
      wslot *s;
      if (w_skip_bytes(&c, 8)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op_i64_const, op);
      if (s) {
        uint64_t bits = ld64(c.p - 8);
        s->a = (uint32_t)bits;
        s->b = (uint32_t)(bits >> 32);
      }
      cs->h += 1;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    case WOP_I32_LOAD:
    case WOP_I64_LOAD:
    case WOP_F32_LOAD:
    case WOP_F64_LOAD:
    case WOP_I32_LOAD8_S:
    case WOP_I32_LOAD8_U:
    case WOP_I32_LOAD16_S:
    case WOP_I32_LOAD16_U:
    case WOP_I64_LOAD8_S:
    case WOP_I64_LOAD8_U:
    case WOP_I64_LOAD16_S:
    case WOP_I64_LOAD16_U:
    case WOP_I64_LOAD32_S:
    case WOP_I64_LOAD32_U:
    case WOP_I32_STORE:
    case WOP_I64_STORE:
    case WOP_F32_STORE:
    case WOP_F64_STORE:
    case WOP_I32_STORE8:
    case WOP_I32_STORE16:
    case WOP_I64_STORE8:
    case WOP_I64_STORE16:
    case WOP_I64_STORE32: {
      uint32_t align, off;
      wslot *s;
      void (*fn)(wctx *, const wslot *) = NULL;
      int is_store = 0;
      if (w_u32(&c, &align) || w_u32(&c, &off)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      switch (op) {
      case WOP_I32_LOAD:
        fn = op_i32_load;
        break;
      case WOP_I64_LOAD:
        fn = op_i64_load;
        break;
      case WOP_F32_LOAD:
        fn = op_f32_load;
        break;
      case WOP_F64_LOAD:
        fn = op_f64_load;
        break;
      case WOP_I32_LOAD8_S:
        fn = op_i32_load8_s;
        break;
      case WOP_I32_LOAD8_U:
        fn = op_i32_load8_u;
        break;
      case WOP_I32_LOAD16_S:
        fn = op_i32_load16_s;
        break;
      case WOP_I32_LOAD16_U:
        fn = op_i32_load16_u;
        break;
      case WOP_I64_LOAD8_S:
        fn = op_i64_load8_s;
        break;
      case WOP_I64_LOAD8_U:
        fn = op_i64_load8_u;
        break;
      case WOP_I64_LOAD16_S:
        fn = op_i64_load16_s;
        break;
      case WOP_I64_LOAD16_U:
        fn = op_i64_load16_u;
        break;
      case WOP_I64_LOAD32_S:
        fn = op_i64_load32_s;
        break;
      case WOP_I64_LOAD32_U:
        fn = op_i64_load32_u;
        break;
      case WOP_I32_STORE:
        fn = op_i32_store;
        is_store = 1;
        break;
      case WOP_I64_STORE:
        fn = op_i64_store;
        is_store = 1;
        break;
      case WOP_F32_STORE:
        fn = op_f32_store;
        is_store = 1;
        break;
      case WOP_F64_STORE:
        fn = op_f64_store;
        is_store = 1;
        break;
      case WOP_I32_STORE8:
        fn = op_i32_store8;
        is_store = 1;
        break;
      case WOP_I32_STORE16:
        fn = op_i32_store16;
        is_store = 1;
        break;
      case WOP_I64_STORE8:
        fn = op_i64_store8;
        is_store = 1;
        break;
      case WOP_I64_STORE16:
        fn = op_i64_store16;
        is_store = 1;
        break;
      case WOP_I64_STORE32:
        fn = op_i64_store32;
        is_store = 1;
        break;
      }
      s = cemit(cs, fn, op);
      if (s)
        s->a = off;
      cs->h += is_store ? -2 : 0;
      break;
    }
    case WOP_MEMORY_SIZE:
      if (w_skip_bytes(&c, 1)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      cemit(cs, op_memory_size, op);
      cs->h += 1;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    case WOP_MEMORY_GROW:
      if (w_skip_bytes(&c, 1)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      cemit(cs, op_memory_grow, op);
      break;
    case WOP_REF_NULL:
      if (w_skip_bytes(&c, 1)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      cemit(cs, op_push0, op);
      cs->h += 1;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    case WOP_REF_IS_NULL:
      cemit(cs, op_ref_is_null, op);
      break;
    case WOP_TABLE_GET:
    case WOP_TABLE_SET: {
      uint32_t tbl;
      wslot *s;
      if (w_u32(&c, &tbl)) {
        cserr(cs, "unexpected end");
        return -1;
      }
      s = cemit(cs, op == WOP_TABLE_GET ? op_table_get : op_table_set, op);
      if (s)
        s->a = tbl;
      if (op == WOP_TABLE_GET) {
        /* peek-replace: pops the index, pushes the value — net 0 */
      } else {
        cs->h -= 2;
      }
      break;
    }
    case WOP_REF_FUNC: {
      uint32_t fi;
      wslot *s;
      if (w_u32(&c, &fi) || fi >= w_total_funcs(m)) {
        cserr(cs, "unknown function");
        return -1;
      }
      s = cemit(cs, op_ref_func, op);
      if (s)
        s->aux = &cs->in->cbs[fi];
      cs->h += 1;
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
    default:
      /* numeric handlers: fixed signatures */
      switch (op) {
      /* unary i32 (h unchanged) */
      case WOP_I32_EQZ:
        cemit(cs, op_i32_eqz, op);
        break;
      case WOP_I32_CLZ:
        cemit(cs, op_i32_clz, op);
        break;
      case WOP_I32_CTZ:
        cemit(cs, op_i32_ctz, op);
        break;
      case WOP_I32_POPCNT:
        cemit(cs, op_i32_popcnt, op);
        break;
      case WOP_I32_EXTEND8_S:
        cemit(cs, op_i32_extend8_s, op);
        break;
      case WOP_I32_EXTEND16_S:
        cemit(cs, op_i32_extend16_s, op);
        break;
      case WOP_I32_WRAP_I64:
        cemit(cs, op_i32_wrap_i64, op);
        break;
      case WOP_I32_TRUNC_F32_S:
        cemit(cs, op_i32_trunc_f32_s, op);
        break;
      case WOP_I32_TRUNC_F32_U:
        cemit(cs, op_i32_trunc_f32_u, op);
        break;
      case WOP_I32_TRUNC_F64_S:
        cemit(cs, op_i32_trunc_f64_s, op);
        break;
      case WOP_I32_TRUNC_F64_U:
        cemit(cs, op_i32_trunc_f64_u, op);
        break;
      case WOP_I32_REINTERPRET_F32:
        break; /* identity */
      /* binary i32 (h-1) */
      case WOP_I32_EQ:
        cemit(cs, op_i32_eq, op);
        cs->h -= 1;
        break;
      case WOP_I32_NE:
        cemit(cs, op_i32_ne, op);
        cs->h -= 1;
        break;
      case WOP_I32_LT_S:
        cemit(cs, op_i32_lt_s, op);
        cs->h -= 1;
        break;
      case WOP_I32_LT_U:
        cemit(cs, op_i32_lt_u, op);
        cs->h -= 1;
        break;
      case WOP_I32_GT_S:
        cemit(cs, op_i32_gt_s, op);
        cs->h -= 1;
        break;
      case WOP_I32_GT_U:
        cemit(cs, op_i32_gt_u, op);
        cs->h -= 1;
        break;
      case WOP_I32_LE_S:
        cemit(cs, op_i32_le_s, op);
        cs->h -= 1;
        break;
      case WOP_I32_LE_U:
        cemit(cs, op_i32_le_u, op);
        cs->h -= 1;
        break;
      case WOP_I32_GE_S:
        cemit(cs, op_i32_ge_s, op);
        cs->h -= 1;
        break;
      case WOP_I32_GE_U:
        cemit(cs, op_i32_ge_u, op);
        cs->h -= 1;
        break;
      case WOP_I32_ADD:
        cemit(cs, op_i32_add, op);
        cs->h -= 1;
        break;
      case WOP_I32_SUB:
        cemit(cs, op_i32_sub, op);
        cs->h -= 1;
        break;
      case WOP_I32_MUL:
        cemit(cs, op_i32_mul, op);
        cs->h -= 1;
        break;
      case WOP_I32_DIV_S:
        cemit(cs, op_i32_div_s, op);
        cs->h -= 1;
        break;
      case WOP_I32_DIV_U:
        cemit(cs, op_i32_div_u, op);
        cs->h -= 1;
        break;
      case WOP_I32_REM_S:
        cemit(cs, op_i32_rem_s, op);
        cs->h -= 1;
        break;
      case WOP_I32_REM_U:
        cemit(cs, op_i32_rem_u, op);
        cs->h -= 1;
        break;
      case WOP_I32_AND:
        cemit(cs, op_i32_and, op);
        cs->h -= 1;
        break;
      case WOP_I32_OR:
        cemit(cs, op_i32_or, op);
        cs->h -= 1;
        break;
      case WOP_I32_XOR:
        cemit(cs, op_i32_xor, op);
        cs->h -= 1;
        break;
      case WOP_I32_SHL:
        cemit(cs, op_i32_shl, op);
        cs->h -= 1;
        break;
      case WOP_I32_SHR_S:
        cemit(cs, op_i32_shr_s, op);
        cs->h -= 1;
        break;
      case WOP_I32_SHR_U:
        cemit(cs, op_i32_shr_u, op);
        cs->h -= 1;
        break;
      case WOP_I32_ROTL:
        cemit(cs, op_i32_rotl, op);
        cs->h -= 1;
        break;
      case WOP_I32_ROTR:
        cemit(cs, op_i32_rotr, op);
        cs->h -= 1;
        break;
      /* unary i64 */
      case WOP_I64_EQZ:
        cemit(cs, op_i64_eqz, op);
        break;
      case WOP_I64_CLZ:
        cemit(cs, op_i64_clz, op);
        break;
      case WOP_I64_CTZ:
        cemit(cs, op_i64_ctz, op);
        break;
      case WOP_I64_POPCNT:
        cemit(cs, op_i64_popcnt, op);
        break;
      case WOP_I64_EXTEND8_S:
        cemit(cs, op_i64_extend8_s, op);
        break;
      case WOP_I64_EXTEND16_S:
        cemit(cs, op_i64_extend16_s, op);
        break;
      case WOP_I64_EXTEND32_S:
        cemit(cs, op_i64_extend32_s, op);
        break;
      case WOP_I64_EXTEND_I32_S:
        cemit(cs, op_i64_extend_i32_s, op);
        break;
      case WOP_I64_EXTEND_I32_U:
        cemit(cs, op_i64_extend_i32_u, op);
        break;
      case WOP_I64_TRUNC_F32_S:
        cemit(cs, op_i64_trunc_f32_s, op);
        break;
      case WOP_I64_TRUNC_F32_U:
        cemit(cs, op_i64_trunc_f32_u, op);
        break;
      case WOP_I64_TRUNC_F64_S:
        cemit(cs, op_i64_trunc_f64_s, op);
        break;
      case WOP_I64_TRUNC_F64_U:
        cemit(cs, op_i64_trunc_f64_u, op);
        break;
      case WOP_I64_REINTERPRET_F64:
        break;
      /* binary i64 */
      case WOP_I64_EQ:
        cemit(cs, op_i64_eq, op);
        cs->h -= 1;
        break;
      case WOP_I64_NE:
        cemit(cs, op_i64_ne, op);
        cs->h -= 1;
        break;
      case WOP_I64_LT_S:
        cemit(cs, op_i64_lt_s, op);
        cs->h -= 1;
        break;
      case WOP_I64_LT_U:
        cemit(cs, op_i64_lt_u, op);
        cs->h -= 1;
        break;
      case WOP_I64_GT_S:
        cemit(cs, op_i64_gt_s, op);
        cs->h -= 1;
        break;
      case WOP_I64_GT_U:
        cemit(cs, op_i64_gt_u, op);
        cs->h -= 1;
        break;
      case WOP_I64_LE_S:
        cemit(cs, op_i64_le_s, op);
        cs->h -= 1;
        break;
      case WOP_I64_LE_U:
        cemit(cs, op_i64_le_u, op);
        cs->h -= 1;
        break;
      case WOP_I64_GE_S:
        cemit(cs, op_i64_ge_s, op);
        cs->h -= 1;
        break;
      case WOP_I64_GE_U:
        cemit(cs, op_i64_ge_u, op);
        cs->h -= 1;
        break;
      case WOP_I64_ADD:
        cemit(cs, op_i64_add, op);
        cs->h -= 1;
        break;
      case WOP_I64_SUB:
        cemit(cs, op_i64_sub, op);
        cs->h -= 1;
        break;
      case WOP_I64_MUL:
        cemit(cs, op_i64_mul, op);
        cs->h -= 1;
        break;
      case WOP_I64_DIV_S:
        cemit(cs, op_i64_div_s, op);
        cs->h -= 1;
        break;
      case WOP_I64_DIV_U:
        cemit(cs, op_i64_div_u, op);
        cs->h -= 1;
        break;
      case WOP_I64_REM_S:
        cemit(cs, op_i64_rem_s, op);
        cs->h -= 1;
        break;
      case WOP_I64_REM_U:
        cemit(cs, op_i64_rem_u, op);
        cs->h -= 1;
        break;
      case WOP_I64_AND:
        cemit(cs, op_i64_and, op);
        cs->h -= 1;
        break;
      case WOP_I64_OR:
        cemit(cs, op_i64_or, op);
        cs->h -= 1;
        break;
      case WOP_I64_XOR:
        cemit(cs, op_i64_xor, op);
        cs->h -= 1;
        break;
      case WOP_I64_SHL:
        cemit(cs, op_i64_shl, op);
        cs->h -= 1;
        break;
      case WOP_I64_SHR_S:
        cemit(cs, op_i64_shr_s, op);
        cs->h -= 1;
        break;
      case WOP_I64_SHR_U:
        cemit(cs, op_i64_shr_u, op);
        cs->h -= 1;
        break;
      case WOP_I64_ROTL:
        cemit(cs, op_i64_rotl, op);
        cs->h -= 1;
        break;
      case WOP_I64_ROTR:
        cemit(cs, op_i64_rotr, op);
        cs->h -= 1;
        break;
      /* f32 */
      case WOP_F32_EQ:
        cemit(cs, op_f32_eq, op);
        cs->h -= 1;
        break;
      case WOP_F32_NE:
        cemit(cs, op_f32_ne, op);
        cs->h -= 1;
        break;
      case WOP_F32_LT:
        cemit(cs, op_f32_lt, op);
        cs->h -= 1;
        break;
      case WOP_F32_GT:
        cemit(cs, op_f32_gt, op);
        cs->h -= 1;
        break;
      case WOP_F32_LE:
        cemit(cs, op_f32_le, op);
        cs->h -= 1;
        break;
      case WOP_F32_GE:
        cemit(cs, op_f32_ge, op);
        cs->h -= 1;
        break;
      case WOP_F32_ABS:
        cemit(cs, op_f32_abs, op);
        break;
      case WOP_F32_NEG:
        cemit(cs, op_f32_neg, op);
        break;
      case WOP_F32_CEIL:
        cemit(cs, op_f32_ceil, op);
        break;
      case WOP_F32_FLOOR:
        cemit(cs, op_f32_floor, op);
        break;
      case WOP_F32_TRUNC:
        cemit(cs, op_f32_trunc, op);
        break;
      case WOP_F32_NEAREST:
        cemit(cs, op_f32_nearest, op);
        break;
      case WOP_F32_SQRT:
        cemit(cs, op_f32_sqrt, op);
        break;
      case WOP_F32_ADD:
        cemit(cs, op_f32_add, op);
        cs->h -= 1;
        break;
      case WOP_F32_SUB:
        cemit(cs, op_f32_sub, op);
        cs->h -= 1;
        break;
      case WOP_F32_MUL:
        cemit(cs, op_f32_mul, op);
        cs->h -= 1;
        break;
      case WOP_F32_DIV:
        cemit(cs, op_f32_div, op);
        cs->h -= 1;
        break;
      case WOP_F32_MIN:
        cemit(cs, op_f32_min, op);
        cs->h -= 1;
        break;
      case WOP_F32_MAX:
        cemit(cs, op_f32_max, op);
        cs->h -= 1;
        break;
      case WOP_F32_COPYSIGN:
        cemit(cs, op_f32_copysign, op);
        cs->h -= 1;
        break;
      case WOP_F32_CONVERT_I32_S:
        cemit(cs, op_f32_convert_i32_s, op);
        break;
      case WOP_F32_CONVERT_I32_U:
        cemit(cs, op_f32_convert_i32_u, op);
        break;
      case WOP_F32_CONVERT_I64_S:
        cemit(cs, op_f32_convert_i64_s, op);
        break;
      case WOP_F32_CONVERT_I64_U:
        cemit(cs, op_f32_convert_i64_u, op);
        break;
      case WOP_F32_DEMOTE_F64:
        cemit(cs, op_f32_demote_f64, op);
        break;
      case WOP_F32_REINTERPRET_I32:
        break;
      /* f64 */
      case WOP_F64_EQ:
        cemit(cs, op_f64_eq, op);
        cs->h -= 1;
        break;
      case WOP_F64_NE:
        cemit(cs, op_f64_ne, op);
        cs->h -= 1;
        break;
      case WOP_F64_LT:
        cemit(cs, op_f64_lt, op);
        cs->h -= 1;
        break;
      case WOP_F64_GT:
        cemit(cs, op_f64_gt, op);
        cs->h -= 1;
        break;
      case WOP_F64_LE:
        cemit(cs, op_f64_le, op);
        cs->h -= 1;
        break;
      case WOP_F64_GE:
        cemit(cs, op_f64_ge, op);
        cs->h -= 1;
        break;
      case WOP_F64_ABS:
        cemit(cs, op_f64_abs, op);
        break;
      case WOP_F64_NEG:
        cemit(cs, op_f64_neg, op);
        break;
      case WOP_F64_CEIL:
        cemit(cs, op_f64_ceil, op);
        break;
      case WOP_F64_FLOOR:
        cemit(cs, op_f64_floor, op);
        break;
      case WOP_F64_TRUNC:
        cemit(cs, op_f64_trunc, op);
        break;
      case WOP_F64_NEAREST:
        cemit(cs, op_f64_nearest, op);
        break;
      case WOP_F64_SQRT:
        cemit(cs, op_f64_sqrt, op);
        break;
      case WOP_F64_ADD:
        cemit(cs, op_f64_add, op);
        cs->h -= 1;
        break;
      case WOP_F64_SUB:
        cemit(cs, op_f64_sub, op);
        cs->h -= 1;
        break;
      case WOP_F64_MUL:
        cemit(cs, op_f64_mul, op);
        cs->h -= 1;
        break;
      case WOP_F64_DIV:
        cemit(cs, op_f64_div, op);
        cs->h -= 1;
        break;
      case WOP_F64_MIN:
        cemit(cs, op_f64_min, op);
        cs->h -= 1;
        break;
      case WOP_F64_MAX:
        cemit(cs, op_f64_max, op);
        cs->h -= 1;
        break;
      case WOP_F64_COPYSIGN:
        cemit(cs, op_f64_copysign, op);
        cs->h -= 1;
        break;
      case WOP_F64_CONVERT_I32_S:
        cemit(cs, op_f64_convert_i32_s, op);
        break;
      case WOP_F64_CONVERT_I32_U:
        cemit(cs, op_f64_convert_i32_u, op);
        break;
      case WOP_F64_CONVERT_I64_S:
        cemit(cs, op_f64_convert_i64_s, op);
        break;
      case WOP_F64_CONVERT_I64_U:
        cemit(cs, op_f64_convert_i64_u, op);
        break;
      case WOP_F64_PROMOTE_F32:
        cemit(cs, op_f64_promote_f32, op);
        break;
      case WOP_F64_REINTERPRET_I64:
        break;
      default:
        cserr(cs, "illegal opcode");
        return -1;
      }
      if (cs->live && cs->h > cs->maxh)
        cs->maxh = cs->h;
      break;
    }
  }
done:
  if (c.p != c.end) {
    cserr(cs, "unexpected end");
    return -1;
  }
  return 0;
}

static void snprintf_mini(char *dst, size_t cap, const char *msg);

/* ========================================================= instantiation */

wasm_limits wasm_limits_default(void) {
  wasm_limits l = {.mem_max_pages = 65536, /* wasm max: 4 GiB */
                   .value_stack_bytes = 1 << 20,
                   .call_depth = 1024};
  return l;
}

const char *wasm_trap_name(int trap) {
  switch (trap) {
  case WTRAP_NONE:
    return "ok";
  case WTRAP_UNREACHABLE:
    return "unreachable";
  case WTRAP_OOB_MEMORY:
    return "out of bounds memory access";
  case WTRAP_OOB_TABLE:
    return "undefined element";
  case WTRAP_DIV_ZERO:
    return "integer divide by zero";
  case WTRAP_INT_OVERFLOW:
    return "integer overflow";
  case WTRAP_BAD_TYPE:
    return "indirect call type mismatch";
  case WTRAP_UNINIT_ELEM:
    return "uninitialized element";
  case WTRAP_EXHAUSTED_STACK:
  case WTRAP_EXHAUSTED_CALLS:
    return "call stack exhausted";
  case WTRAP_DATA_OOB:
    return "out of bounds data access";
  case WTRAP_ELEMOFF_OOB:
    return "out of bounds table access";
  case WTRAP_TABLE_OOB:
    return "out of bounds table access";
  case WTRAP_BAD_CONV:
    return "invalid conversion to integer";
  default:
    return "engine error";
  }
}

const wexport *wasm_module_find_export_n(const wasm_module *m,
                                         const uint8_t *name, uint32_t len) {
  for (uint32_t i = 0; i < m->nexports; i++) {
    if (m->exports[i].name.len == len &&
        memcmp(m->exports[i].name.ptr, name, len) == 0)
      return &m->exports[i];
  }
  return NULL;
}

const wexport *wasm_module_find_export(const wasm_module *m, const char *name) {
  size_t len = 0;
  while (name[len])
    len++;
  return wasm_module_find_export_n(m, (const uint8_t *)name, (uint32_t)len);
}

/* evaluate a validated const expr to a raw slot value */
/* value type of global #gi (imports take the lowest indexes) */
static uint8_t global_type_of(const wasm_module *m, uint32_t gi) {
  uint32_t seen = 0;
  for (uint32_t i = 0; i < m->nimports; i++) {
    if (m->imports[i].kind != WK_GLOBAL)
      continue;
    if (seen == gi)
      return m->imports[i].gt;
    seen++;
  }
  return m->globals[gi - m->nimp_globals].type;
}

/* evaluate a constant expression (global init / elem+data offset);
 * mirrors check_const_expr: consts, global.get of already-initialized
 * immutable globals, ref.null/ref.func, extended-const i32/i64
 * add/sub/mul. Produces exactly one value. */
static int eval_const(wasm_instance *in, const uint8_t *p, size_t len,
                      uint64_t *out, char *err, size_t errsz) {
  wcur c = {p, p + len};
  uint64_t stack[16];
  int depth = 0;

  while (1) {
    uint8_t op;
    if (c.p >= c.end) {
      if (err)
        snprintf_mini(err, errsz, "unexpected end");
      return -1;
    }
    op = *c.p++;
    switch (op) {
    case WOP_I32_CONST: {
      int32_t x;
      if (w_s32(&c, &x))
        return -1;
      stack[depth] = (uint32_t)x;
      depth++;
      break;
    }
    case WOP_I64_CONST: {
      int64_t x;
      if (w_s64(&c, &x))
        return -1;
      stack[depth] = (uint64_t)x;
      depth++;
      break;
    }
    case WOP_F32_CONST: {
      if (c.p + 4 > c.end)
        return -1;
      stack[depth] = ld32(c.p);
      depth++;
      c.p += 4;
      break;
    }
    case WOP_F64_CONST: {
      if (c.p + 8 > c.end)
        return -1;
      stack[depth] = ld64(c.p);
      depth++;
      c.p += 8;
      break;
    }
    case WOP_GLOBAL_GET: {
      /* imported globals are initialized first; local
       * ones in declaration order — both are
       * instantiated before their first const use
       * (the validator enforces immutability) */
      uint32_t gi;
      if (w_u32(&c, &gi) || gi >= in->nglobals) {
        if (err)
          snprintf_mini(err, errsz, "unknown global");
        return -1;
      }
      stack[depth] = in->globals[gi];
      depth++;
      break;
    }
    case WOP_REF_NULL:
      if (c.p >= c.end)
        return -1;
      c.p++;
      stack[depth] = 0;
      depth++;
      break;
    case WOP_REF_FUNC: {
      uint32_t fi;
      if (w_u32(&c, &fi) || fi >= w_total_funcs(in->m))
        return -1;
      stack[depth] = (uint64_t)(uintptr_t)&in->cbs[fi];
      depth++;
      break;
    }
    case WOP_I32_ADD:
    case WOP_I32_SUB:
    case WOP_I32_MUL: {
      uint32_t a, b;
      if (depth < 2)
        goto bad;
      b = (uint32_t)stack[depth - 1];
      a = (uint32_t)stack[depth - 2];
      depth--;
      stack[depth - 1] = op == WOP_I32_ADD   ? (uint32_t)(a + b)
                         : op == WOP_I32_SUB ? (uint32_t)(a - b)
                                             : (uint32_t)(a * b);
      break;
    }
    case WOP_I64_ADD:
    case WOP_I64_SUB:
    case WOP_I64_MUL: {
      uint64_t a, b;
      if (depth < 2)
        goto bad;
      b = stack[depth - 1];
      a = stack[depth - 2];
      depth--;
      stack[depth - 1] = op == WOP_I64_ADD   ? a + b
                         : op == WOP_I64_SUB ? a - b
                                             : a * b;
      break;
    }
    case WOP_END:
      if (depth != 1) {
        if (err)
          snprintf_mini(err, errsz, "bad constant");
        return -1;
      }
      *out = stack[0];
      return 0;
    default:
      goto bad;
    }
    if (depth > 16) {
      if (err)
        snprintf_mini(err, errsz,
                      "constant expression too "
                      "deeply nested");
      return -1;
    }
  }
bad:
  if (err)
    snprintf_mini(err, errsz, "constant expression required");
  return -1;
}

static void snprintf_mini(char *dst, size_t cap, const char *msg) {
  size_t i = 0;
  while (msg[i] && i + 1 < cap) {
    dst[i] = msg[i];
    i++;
  }
  dst[i] = 0;
}

/* compile all local functions into per-instance slot pools */
static int compile_funcs(wasm_instance *in, char *err, size_t errsz) {
  const wasm_module *m = in->m;
  cstate cs;
  uint32_t i;

  memset(&cs, 0, sizeof(cs));
  cs.m = m;
  cs.in = in;
  cs.err = err;
  cs.errsz = errsz;
  cs.blk = (cblk *)in->al->alloc(in->al->ctx, 256 * sizeof(cblk));
  if (!cs.blk) {
    snprintf_mini(err, errsz, "out of memory");
    return -1;
  }

  for (i = 0; i < m->nfuncs; i++) {
    uint32_t typeidx = m->func_types[m->nimp_funcs + i];
    uint32_t extra = 0;
    size_t pool_sz;
    wslot *pool;
    wcallobj *cb = &in->cbs[m->nimp_funcs + i];

    /* pass 1: count */
    cs.emit = 0;
    cs.slots = NULL;
    cs.ops = NULL;
    cs.targets = NULL;
    cs.tlink = NULL;
    if (compile_walk(&cs, &m->funcs[i], typeidx, &extra)) {
      in->al->free(in->al->ctx, cs.blk);
      return -1;
    }
    pool_sz = (size_t)cs.ns * sizeof(wslot) +
              (size_t)(cs.nt ? cs.nt : 1) * sizeof(wtarget) +
              (size_t)(cs.nt ? cs.nt : 1) * sizeof(uint32_t) +
              (size_t)cs.ns * (2 * sizeof(uint8_t) + sizeof(uint32_t));
    pool = (wslot *)in->al->alloc(in->al->ctx, pool_sz);
    if (!pool) {
      snprintf_mini(err, errsz, "out of memory");
      return -1;
    }
    /* pass 2: emit */
    cs.emit = 1;
    cs.slots = pool;
    cs.targets = (wtarget *)(pool + cs.ns);
    cs.tlink = (uint32_t *)(cs.targets + (cs.nt ? cs.nt : 1));
    cs.ops = (uint8_t *)(cs.tlink + (cs.nt ? cs.nt : 1));
    cs.heights = (uint32_t *)(cs.ops + cs.ns);
    cs.reach = (uint8_t *)(cs.heights + cs.ns);
    if (compile_walk(&cs, &m->funcs[i], typeidx, &extra)) {
      in->al->free(in->al->ctx, cs.blk);
      return -1;
    }

    cb->entry = pool;
    cb->typeidx = typeidx;
    cb->nparams = m->types[typeidx].nparams;
    cb->nresults = m->types[typeidx].nresults;
    cb->nlocals_extra = extra;
    cb->maxstack = cs.maxh;
    cb->ns = cs.ns;
    cb->ops = cs.ops;
    cb->heights = cs.heights;
    cb->reach = cs.reach;
    cb->pool = pool;
  }
  in->al->free(in->al->ctx, cs.blk);
  return 0;
}

/* run one call object from a fresh engine state */
static int run_cb(wasm_instance *in, const wcallobj *cb, const wasm_val *params,
                  uint32_t nparams, wasm_val *results, uint32_t nresults,
                  char *err, size_t errsz) {
  const wfunctype *ft = &in->m->types[cb->typeidx];
  wctx *t = &in->t;
  uint32_t i;

  if (nparams != cb->nparams || nresults != cb->nresults) {
    snprintf_mini(err, errsz, "export arity mismatch");
    return -1;
  }
  if (t->sp_base + cb->nparams + cb->nlocals_extra + cb->maxstack > t->sp_end) {
    snprintf_mini(err, errsz, wasm_trap_name(WTRAP_EXHAUSTED_STACK));
    return WTRAP_EXHAUSTED_STACK;
  }

  t->trap = 0;
  t->stop = 0;
  t->exit_code = 0;
  t->sp = t->sp_base;
  t->fb = t->sp_base;
  t->fp = 0;
  t->frames[0].ret_pc = &finish_slot;
  t->frames[0].ret_sp = t->sp_base;
  t->frames[0].caller_fb = t->sp_base;

  for (i = 0; i < nparams; i++)
    t->sp_base[i] = val_to_slot(ft->params[i], &params[i]);
  for (i = nparams; i < nparams + cb->nlocals_extra; i++)
    t->sp_base[i] = 0;
  t->sp = t->sp_base + nparams + cb->nlocals_extra;

  cb->entry->fn(t, cb->entry); /* returns via op_finish/op_trap_end */

  for (i = 0; i < nresults; i++)
    slot_to_val(ft->results[i], t->sp_base[i], &results[i]);
  t->fp = -1; /* engine idle (cross-instance imports check this) */
  if (t->trap) {
    snprintf_mini(err, errsz, wasm_trap_name(t->trap));
    return t->trap;
  }
  return 0;
}

static void *walloc_zero(wasm_alloc *al, uint64_t n);

static wasm_instance *instance_new_common(const wasm_module *m,
                                          const wasm_host_imports *hi,
                                          const wasm_limits *lim,
                                          wasm_alloc *al, const char *backend,
                                          char *err, size_t errsz) {
  wasm_instance *in;
  uint32_t i;
  char ebuf[128];

  wasm_limits limdef;

  if (!al)
    al = &wasm_alloc_libc;
  limdef = wasm_limits_default();
  if (!lim)
    lim = &limdef;
  else {
    /* fill unspecified fields from the defaults */
    limdef = *lim;
    if (!limdef.mem_max_pages)
      limdef.mem_max_pages = wasm_limits_default().mem_max_pages;
    if (!limdef.value_stack_bytes)
      limdef.value_stack_bytes = wasm_limits_default().value_stack_bytes;
    if (!limdef.call_depth)
      limdef.call_depth = wasm_limits_default().call_depth;
    lim = &limdef;
  }

  /* imports: funcs/globals are instantiated; memories become a
   * private instance memory with the declared limits (true host
   * shared memories need linking); tables are not supported */
  for (i = 0; i < m->nimports; i++) {
    if (m->imports[i].kind != WK_FUNC && m->imports[i].kind != WK_GLOBAL &&
        m->imports[i].kind != WK_MEMORY) {
      snprintf_mini(err, errsz,
                    "unsupported import kind "
                    "(only func/global/memory imports)");
      return NULL;
    }
  }
  if (m->nimp_funcs && (!hi || !hi->fns)) {
    snprintf_mini(err, errsz, "unknown import");
    return NULL;
  }

  in = (wasm_instance *)al->alloc(al->ctx, sizeof(*in));
  if (!in)
    goto oom;
  memset(in, 0, sizeof(*in));
  in->m = m;
  in->al = al;
  in->lim = *lim;
  in->ncb = w_total_funcs(m);

  /* call objects + host entries */
  in->cbs = (wcallobj *)al->alloc(al->ctx, (in->ncb ? in->ncb : 1) * sizeof(wcallobj));
  in->hosts = (whost *)al->alloc(
      al->ctx, (m->nimp_funcs ? m->nimp_funcs : 1) * sizeof(whost));
  if (!in->cbs || !in->hosts)
    goto oom;
  memset(in->cbs, 0, (in->ncb ? in->ncb : 1) * sizeof(wcallobj));
  memset(in->hosts, 0, (m->nimp_funcs ? m->nimp_funcs : 1) * sizeof(whost));
  for (i = 0; i < m->nimp_funcs; i++) {
    const wfunctype *ft = &m->types[m->func_types[i]];
    wslot *thunk = (wslot *)al->alloc(al->ctx, sizeof(wslot));
    if (!thunk)
      goto oom;
    *thunk = (wslot){.fn = op_host_thunk,
                     .next = NULL,
                     .aux = &in->hosts[i],
                     .a = 0,
                     .b = 0,
                     .c = 0,
                     .d = 0};
    in->hosts[i] = (whost){.fn = hi->fns[i],
                           .ctx = hi->ctxs ? hi->ctxs[i] : NULL,
                           .typeidx = m->func_types[i]};
    in->cbs[i] = (wcallobj){.entry = thunk,
                            .ns = 0,
                            .typeidx = m->func_types[i],
                            .nparams = ft->nparams,
                            .nresults = ft->nresults,
                            .nlocals_extra = 0,
                            .maxstack = 0,
                            .ops = NULL,
                            .heights = NULL,
                            .reach = NULL,
                            .jit = NULL,
                            .pool = thunk};
  }

  /* memory (single) */
  if (m->nmems) {
    if (m->mems[0].min > lim->mem_max_pages) {
      snprintf_mini(err, errsz, "memory size too large");
      goto fail;
    }
    in->mem_pages = m->mems[0].min;
    /* imported memory: host backing may be larger than the
     * declared minimum (spectest exports 1 page) */
    if (m->nimp_mems && hi && hi->mem_min_pages > in->mem_pages)
      in->mem_pages = hi->mem_min_pages;
    in->mem = (uint8_t *)walloc_zero(al, (uint64_t)in->mem_pages * 65536);
    if (!in->mem)
      goto oom;
  }

  /* tables (all of them: multi-table modules are supported) */
  if (m->ntables) {
    in->tabs = (struct wtab *)walloc_zero(al, m->ntables * sizeof(struct wtab));
    if (!in->tabs)
      goto oom;
    for (i = 0; i < m->ntables; i++) {
      in->tabs[i].len = m->tables[i].lim.min;
      in->tabs[i].slots =
          (wcallobj **)al->alloc(al->ctx, (in->tabs[i].len ? in->tabs[i].len : 1) *
                                 sizeof(wcallobj *));
      if (!in->tabs[i].slots)
        goto oom;
      memset(in->tabs[i].slots, 0,
             (in->tabs[i].len ? in->tabs[i].len : 1) * sizeof(wcallobj *));
    }
  }
  if (m->nelems) {
    in->elem_dropped = (uint8_t *)walloc_zero(al, m->nelems);
    if (!in->elem_dropped)
      goto oom;
  }

  /* globals: imported first (host-provided initial values), then
   * module-defined ones (const-expr initialized; the exprs may
   * global.get the imported ones, so imports are set up first) */
  in->nglobals = m->nimp_globals + m->nglobals;
  if (in->nglobals) {
    in->globals = (uint64_t *)al->alloc(al->ctx, in->nglobals * sizeof(uint64_t));
    if (!in->globals)
      goto oom;
    memset(in->globals, 0, in->nglobals * sizeof(uint64_t));
    for (i = 0; i < m->nimp_globals; i++) {
      if (hi && hi->gvals)
        in->globals[i] = val_to_slot(hi->gvals[i].type, &hi->gvals[i]);
    }
    for (i = 0; i < m->nglobals; i++) {
      if (eval_const(in, m->globals[i].init, m->globals[i].init_len,
                     &in->globals[m->nimp_globals + i], ebuf, sizeof(ebuf))) {
        snprintf_mini(err, errsz, ebuf);
        goto fail;
      }
    }
  }

  /* data drop flags */
  if (m->ndatas) {
    in->data_dropped = (uint8_t *)al->alloc(al->ctx, m->ndatas);
    if (!in->data_dropped)
      goto oom;
    memset(in->data_dropped, 0, m->ndatas);
  }

  /* engine thread */
  in->vstack = (uint64_t *)al->alloc(al->ctx, lim->value_stack_bytes);
  in->frames = (struct wctx::wframe *)al->alloc(al->ctx, lim->call_depth * sizeof(struct wctx::wframe));
  if (!in->vstack || !in->frames)
    goto oom;
  in->t.inst = in;
  in->t.sp_base = in->vstack;
  in->t.sp_end = in->vstack + lim->value_stack_bytes / sizeof(uint64_t);
  in->t.mem = in->mem;
  in->t.mem_bytes = in->mem ? (uint64_t)in->mem_pages * 65536u : 0;
  in->t.frames = in->frames;
  in->t.fp = -1;
  in->t.fp_max = lim->call_depth;

  /* compile local functions (slot IR; the jit, if selected,
   * translates it afterwards and falls back per function) */
  if (compile_funcs(in, err, errsz))
    goto fail;
  if (backend)
    if (wasm_jit_compile_all(in, err, errsz))
      goto fail;

  /* table inline initializers (function-references 0x40 form): the
   * same const expr initializes every element slot */
  for (i = 0; i < m->ntables; i++) {
    if (!m->tables[i].init)
      continue;
    for (uint32_t j = 0; j < in->tabs[i].len; j++) {
      uint64_t v;
      if (eval_const(in, m->tables[i].init, m->tables[i].init_len, &v, ebuf,
                     sizeof(ebuf))) {
        snprintf_mini(err, errsz, ebuf);
        goto fail;
      }
      in->tabs[i].slots[j] = (wcallobj *)(uintptr_t)v;
    }
  }

  /* element segments (active) */
  for (i = 0; i < m->nelems; i++) {
    const welem *e = &m->elems[i];
    if (e->mode != WELEM_ACTIVE)
      continue; /* passive: table.init; decl: ref.func validation only */
    struct wtab *tb = &in->tabs[e->tableidx];
    uint64_t off;
    if (eval_const(in, e->offset, e->offset_len, &off, ebuf, sizeof(ebuf))) {
      snprintf_mini(err, errsz, ebuf);
      goto fail;
    }
    if (off + e->nfuncs > tb->len) {
      snprintf_mini(err, errsz, wasm_trap_name(WTRAP_ELEMOFF_OOB));
      goto fail;
    }
    for (uint32_t j = 0; j < e->nfuncs; j++) {
      const welem_entry *en = &e->funcs[j];
      switch (en->kind) {
      case WEK_NULL:
        tb->slots[off + j] = NULL;
        break;
      case WEK_GLOBAL:
        /* funcref-typed immutable global (the
         * validator checked); slot holds the
         * wcallobj pointer */
        tb->slots[off + j] = (wcallobj *)in->globals[en->idx];
        break;
      default:
        tb->slots[off + j] = &in->cbs[en->idx];
        break;
      }
    }
  }

  /* active and declarative segments are implicitly dropped once
   * instantiation finishes: later table.init sees them as
   * zero-length (elem.wast "implicitly dropped elements") */
  for (i = 0; i < m->nelems; i++)
    if (m->elems[i].mode != WELEM_PASSIVE)
      in->elem_dropped[i] = 1;

  /* data segments (active) */
  for (i = 0; i < m->ndatas; i++) {
    const wdata *d = &m->datas[i];
    if (d->mode != WDATA_ACTIVE)
      continue;
    uint64_t off;
    if (eval_const(in, d->offset, d->offset_len, &off, ebuf, sizeof(ebuf))) {
      snprintf_mini(err, errsz, ebuf);
      goto fail;
    }
    if (!in->mem || off + d->len > in->t.mem_bytes) {
      snprintf_mini(err, errsz, wasm_trap_name(WTRAP_OOB_MEMORY));
      goto fail;
    }
    memcpy(in->mem + off, d->data, d->len);
  }

  /* start function */
  if (m->has_start) {
    wasm_val rv[16];
    char terr[128];
    int r = run_cb(in, &in->cbs[m->start], NULL, 0, rv, 0, terr, sizeof(terr));
    if (r) {
      snprintf_mini(err, errsz, terr);
      goto fail;
    }
  }

  return in;
oom:
  snprintf_mini(err, errsz, "out of memory");
fail:
  wasm_instance_free(in);
  return NULL;
}

wasm_instance *wasm_instance_new(const wasm_module *m,
                                 const wasm_host_imports *hi,
                                 const wasm_limits *lim, wasm_alloc *al,
                                 char *err, size_t errsz) {
  return instance_new_common(m, hi, lim, al, NULL, err, errsz);
}

wasm_instance *wasm_instance_new_backend(const wasm_module *m,
                                         const wasm_host_imports *hi,
                                         const wasm_limits *lim, wasm_alloc *al,
                                         const char *backend, char *err,
                                         size_t errsz) {
  if (backend && strcmp(backend, "interp") != 0) {
    if (strcmp(backend, "jit") != 0) {
      snprintf_mini(err, errsz, "unknown backend");
      return NULL;
    }
    if (!wasm_jit_available()) {
      snprintf_mini(err, errsz, "no jit backend on this host");
      return NULL;
    }
    return instance_new_common(m, hi, lim, al, "jit", err, errsz);
  }
  return instance_new_common(m, hi, lim, al, NULL, err, errsz);
}

void wasm_instance_free(wasm_instance *in) {
  if (!in)
    return;
  wasm_jit_free(in);
  if (in->cbs) /* the OOM path in instance_new_common reaches free with cbs == NULL */
    for (uint32_t i = 0; i < in->ncb; i++)
      if (in->cbs[i].pool)
        in->al->free(in->al->ctx, in->cbs[i].pool);
  in->al->free(in->al->ctx, in->cbs);
  in->al->free(in->al->ctx, in->hosts);
  if (in->tabs) {
    for (uint32_t i = 0; i < in->m->ntables; i++)
      in->al->free(in->al->ctx, in->tabs[i].slots);
    in->al->free(in->al->ctx, in->tabs);
  }
  in->al->free(in->al->ctx, in->elem_dropped);
  if (in->mem)
    in->al->free(in->al->ctx, in->mem);
  in->al->free(in->al->ctx, in->globals);
  in->al->free(in->al->ctx, in->data_dropped);
  in->al->free(in->al->ctx, in->vstack);
  in->al->free(in->al->ctx, in->frames);
  in->al->free(in->al->ctx, in);
}

/* zeroing alloc: uses calloc when the allocator provides one (hosts get
 * lazily-zeroed pages for big memories), else alloc+memset */
static void *walloc_zero(wasm_alloc *al, uint64_t n) {
  void *p;
  if (n > (uint64_t)(size_t)-1)
    return NULL;
  if (al->calloc) {
    p = al->calloc(al->ctx, (size_t)n, 1);
  } else {
    p = al->alloc(al->ctx, (size_t)n);
    if (p)
      memset(p, 0, (size_t)n);
  }
  return p;
}

/* exported-global access for host tooling (wast get/set actions);
 * gidx is the module-level global index (imports first) */
int wasm_instance_get_global(wasm_instance *in, uint32_t gidx, wasm_val *out) {
  if (gidx >= in->nglobals)
    return -1;
  slot_to_val(global_type_of(in->m, gidx), in->globals[gidx], out);
  return 0;
}

int wasm_instance_set_global(wasm_instance *in, uint32_t gidx,
                             const wasm_val *v) {
  if (gidx >= in->nglobals)
    return -1;
  in->globals[gidx] = val_to_slot(global_type_of(in->m, gidx), v);
  return 0;
}

int wasm_instance_mem_grow(wasm_instance *in, uint32_t pages) {
  const wlimits *ml;
  uint32_t cur, cap;
  uint64_t want;
  uint8_t *nm;

  if (!in->m->nmems)
    return -1;
  ml = &in->m->mems[0];
  cur = in->mem_pages;
  want = (uint64_t)cur + pages;
  cap = in->lim.mem_max_pages;
  if (ml->has_max && ml->max < cap)
    cap = ml->max;
  if (want > cap)
    return -1;
  nm = (uint8_t *)walloc_zero(in->al, want * 65536);
  if (!nm)
    return -1;
  if (in->mem) {
    memcpy(nm, in->mem, (size_t)cur * 65536);
    in->al->free(in->al->ctx, in->mem);
  }
  in->mem = nm;
  in->mem_pages = (uint32_t)want;
  in->t.mem = nm;
  in->t.mem_bytes = (uint32_t)(want * 65536);
  return 0;
}

uint32_t wasm_instance_mem_size(wasm_instance *in) { return in->t.mem_bytes; }

uint32_t wasm_instance_exit_code(const wasm_instance *in, int *stopped) {
  if (stopped)
    *stopped = in->t.stop;
  return in->t.exit_code;
}

void *wasm_mem_ptr(wasm_instance *in, uint32_t addr, uint32_t size) {
  if ((uint64_t)addr + size > in->t.mem_bytes)
    return NULL;
  return in->mem + addr;
}

/* busy = an engine call is in flight on this instance's single wctx
 * (cross-instance imports use this to refuse mutual recursion) */
int wasm_instance_busy(const wasm_instance *in) { return in->t.fp != -1; }

int wasm_instance_run_export(wasm_instance *in, const wexport *e,
                             const wasm_val *params, uint32_t nparams,
                             wasm_val *results, uint32_t nresults, char *err,
                             size_t errsz) {
  if (!e || e->kind != WK_FUNC) {
    snprintf_mini(err, errsz, "unknown function");
    return -1;
  }
  return run_cb(in, &in->cbs[e->idx], params, nparams, results, nresults, err,
                errsz);
}

int wasm_instance_run(wasm_instance *in, const char *func,
                      const wasm_val *params, uint32_t nparams,
                      wasm_val *results, uint32_t nresults, char *err,
                      size_t errsz) {
  const wexport *e = wasm_module_find_export(in->m, func);
  return wasm_instance_run_export(in, e, params, nparams, results, nresults,
                                  err, errsz);
}

/* ---------------------------------------------------------- dump */

static const char *const wop_names[] = {
    [(size_t)WOP_UNREACHABLE] = "unreachable",
    [WOP_NOP] = "nop",
    [WOP_BLOCK] = "block",
    [WOP_LOOP] = "loop",
    [WOP_IF] = "if",
    [WOP_ELSE] = "else",
    [WOP_END] = "end",
    [WOP_BR] = "br",
    [WOP_BR_IF] = "br_if",
    [WOP_BR_TABLE] = "br_table",
    [WOP_RETURN] = "return",
    [WOP_CALL] = "call",
    [WOP_CALL_INDIRECT] = "call_indirect",
    [WOP_DROP] = "drop",
    [WOP_SELECT] = "select",
    [WOP_SELECT_T] = "select_t",
    [WOP_LOCAL_GET] = "local_get",
    [WOP_LOCAL_SET] = "local_set",
    [WOP_LOCAL_TEE] = "local_tee",
    [WOP_GLOBAL_GET] = "global_get",
    [WOP_GLOBAL_SET] = "global_set",
    [WOP_TABLE_GET] = "table_get",
    [WOP_TABLE_SET] = "table_set",
    [WOP_I32_LOAD] = "i32_load",
    [WOP_I64_LOAD] = "i64_load",
    [WOP_F32_LOAD] = "f32_load",
    [WOP_F64_LOAD] = "f64_load",
    [WOP_I32_LOAD8_S] = "i32_load8_s",
    [WOP_I32_LOAD8_U] = "i32_load8_u",
    [WOP_I32_LOAD16_S] = "i32_load16_s",
    [WOP_I32_LOAD16_U] = "i32_load16_u",
    [WOP_I64_LOAD8_S] = "i64_load8_s",
    [WOP_I64_LOAD8_U] = "i64_load8_u",
    [WOP_I64_LOAD16_S] = "i64_load16_s",
    [WOP_I64_LOAD16_U] = "i64_load16_u",
    [WOP_I64_LOAD32_S] = "i64_load32_s",
    [WOP_I64_LOAD32_U] = "i64_load32_u",
    [WOP_I32_STORE] = "i32_store",
    [WOP_I64_STORE] = "i64_store",
    [WOP_F32_STORE] = "f32_store",
    [WOP_F64_STORE] = "f64_store",
    [WOP_I32_STORE8] = "i32_store8",
    [WOP_I32_STORE16] = "i32_store16",
    [WOP_I64_STORE8] = "i64_store8",
    [WOP_I64_STORE16] = "i64_store16",
    [WOP_I64_STORE32] = "i64_store32",
    [WOP_MEMORY_SIZE] = "memory_size",
    [WOP_MEMORY_GROW] = "memory_grow",
    [WOP_I32_CONST] = "i32_const",
    [WOP_I64_CONST] = "i64_const",
    [WOP_F32_CONST] = "f32_const",
    [WOP_F64_CONST] = "f64_const",
    [WOP_I32_EQZ] = "i32_eqz",
    [WOP_I32_EQ] = "i32_eq",
    [WOP_I32_NE] = "i32_ne",
    [WOP_I32_LT_S] = "i32_lt_s",
    [WOP_I32_LT_U] = "i32_lt_u",
    [WOP_I32_GT_S] = "i32_gt_s",
    [WOP_I32_GT_U] = "i32_gt_u",
    [WOP_I32_LE_S] = "i32_le_s",
    [WOP_I32_LE_U] = "i32_le_u",
    [WOP_I32_GE_S] = "i32_ge_s",
    [WOP_I32_GE_U] = "i32_ge_u",
    [WOP_I64_EQZ] = "i64_eqz",
    [WOP_I64_EQ] = "i64_eq",
    [WOP_I64_NE] = "i64_ne",
    [WOP_I64_LT_S] = "i64_lt_s",
    [WOP_I64_LT_U] = "i64_lt_u",
    [WOP_I64_GT_S] = "i64_gt_s",
    [WOP_I64_GT_U] = "i64_gt_u",
    [WOP_I64_LE_S] = "i64_le_s",
    [WOP_I64_LE_U] = "i64_le_u",
    [WOP_I64_GE_S] = "i64_ge_s",
    [WOP_I64_GE_U] = "i64_ge_u",
    [WOP_F32_EQ] = "f32_eq",
    [WOP_F32_NE] = "f32_ne",
    [WOP_F32_LT] = "f32_lt",
    [WOP_F32_GT] = "f32_gt",
    [WOP_F32_LE] = "f32_le",
    [WOP_F32_GE] = "f32_ge",
    [WOP_F64_EQ] = "f64_eq",
    [WOP_F64_NE] = "f64_ne",
    [WOP_F64_LT] = "f64_lt",
    [WOP_F64_GT] = "f64_gt",
    [WOP_F64_LE] = "f64_le",
    [WOP_F64_GE] = "f64_ge",
    [WOP_I32_CLZ] = "i32_clz",
    [WOP_I32_CTZ] = "i32_ctz",
    [WOP_I32_POPCNT] = "i32_popcnt",
    [WOP_I32_ADD] = "i32_add",
    [WOP_I32_SUB] = "i32_sub",
    [WOP_I32_MUL] = "i32_mul",
    [WOP_I32_DIV_S] = "i32_div_s",
    [WOP_I32_DIV_U] = "i32_div_u",
    [WOP_I32_REM_S] = "i32_rem_s",
    [WOP_I32_REM_U] = "i32_rem_u",
    [WOP_I32_AND] = "i32_and",
    [WOP_I32_OR] = "i32_or",
    [WOP_I32_XOR] = "i32_xor",
    [WOP_I32_SHL] = "i32_shl",
    [WOP_I32_SHR_S] = "i32_shr_s",
    [WOP_I32_SHR_U] = "i32_shr_u",
    [WOP_I32_ROTL] = "i32_rotl",
    [WOP_I32_ROTR] = "i32_rotr",
    [WOP_I64_CLZ] = "i64_clz",
    [WOP_I64_CTZ] = "i64_ctz",
    [WOP_I64_POPCNT] = "i64_popcnt",
    [WOP_I64_ADD] = "i64_add",
    [WOP_I64_SUB] = "i64_sub",
    [WOP_I64_MUL] = "i64_mul",
    [WOP_I64_DIV_S] = "i64_div_s",
    [WOP_I64_DIV_U] = "i64_div_u",
    [WOP_I64_REM_S] = "i64_rem_s",
    [WOP_I64_REM_U] = "i64_rem_u",
    [WOP_I64_AND] = "i64_and",
    [WOP_I64_OR] = "i64_or",
    [WOP_I64_XOR] = "i64_xor",
    [WOP_I64_SHL] = "i64_shl",
    [WOP_I64_SHR_S] = "i64_shr_s",
    [WOP_I64_SHR_U] = "i64_shr_u",
    [WOP_I64_ROTL] = "i64_rotl",
    [WOP_I64_ROTR] = "i64_rotr",
    [WOP_F32_ABS] = "f32_abs",
    [WOP_F32_NEG] = "f32_neg",
    [WOP_F32_CEIL] = "f32_ceil",
    [WOP_F32_FLOOR] = "f32_floor",
    [WOP_F32_TRUNC] = "f32_trunc",
    [WOP_F32_NEAREST] = "f32_nearest",
    [WOP_F32_SQRT] = "f32_sqrt",
    [WOP_F32_ADD] = "f32_add",
    [WOP_F32_SUB] = "f32_sub",
    [WOP_F32_MUL] = "f32_mul",
    [WOP_F32_DIV] = "f32_div",
    [WOP_F32_MIN] = "f32_min",
    [WOP_F32_MAX] = "f32_max",
    [WOP_F32_COPYSIGN] = "f32_copysign",
    [WOP_F64_ABS] = "f64_abs",
    [WOP_F64_NEG] = "f64_neg",
    [WOP_F64_CEIL] = "f64_ceil",
    [WOP_F64_FLOOR] = "f64_floor",
    [WOP_F64_TRUNC] = "f64_trunc",
    [WOP_F64_NEAREST] = "f64_nearest",
    [WOP_F64_SQRT] = "f64_sqrt",
    [WOP_F64_ADD] = "f64_add",
    [WOP_F64_SUB] = "f64_sub",
    [WOP_F64_MUL] = "f64_mul",
    [WOP_F64_DIV] = "f64_div",
    [WOP_F64_MIN] = "f64_min",
    [WOP_F64_MAX] = "f64_max",
    [WOP_F64_COPYSIGN] = "f64_copysign",
    [WOP_I32_WRAP_I64] = "i32_wrap_i64",
    [WOP_I32_TRUNC_F32_S] = "i32_trunc_f32_s",
    [WOP_I32_TRUNC_F32_U] = "i32_trunc_f32_u",
    [WOP_I32_TRUNC_F64_S] = "i32_trunc_f64_s",
    [WOP_I32_TRUNC_F64_U] = "i32_trunc_f64_u",
    [WOP_I64_EXTEND_I32_S] = "i64_extend_i32_s",
    [WOP_I64_EXTEND_I32_U] = "i64_extend_i32_u",
    [WOP_I64_TRUNC_F32_S] = "i64_trunc_f32_s",
    [WOP_I64_TRUNC_F32_U] = "i64_trunc_f32_u",
    [WOP_I64_TRUNC_F64_S] = "i64_trunc_f64_s",
    [WOP_I64_TRUNC_F64_U] = "i64_trunc_f64_u",
    [WOP_F32_CONVERT_I32_S] = "f32_convert_i32_s",
    [WOP_F32_CONVERT_I32_U] = "f32_convert_i32_u",
    [WOP_F32_CONVERT_I64_S] = "f32_convert_i64_s",
    [WOP_F32_CONVERT_I64_U] = "f32_convert_i64_u",
    [WOP_F32_DEMOTE_F64] = "f32_demote_f64",
    [WOP_F64_CONVERT_I32_S] = "f64_convert_i32_s",
    [WOP_F64_CONVERT_I32_U] = "f64_convert_i32_u",
    [WOP_F64_CONVERT_I64_S] = "f64_convert_i64_s",
    [WOP_F64_CONVERT_I64_U] = "f64_convert_i64_u",
    [WOP_F64_PROMOTE_F32] = "f64_promote_f32",
    [WOP_I32_REINTERPRET_F32] = "i32_reinterpret_f32",
    [WOP_I64_REINTERPRET_F64] = "i64_reinterpret_f64",
    [WOP_F32_REINTERPRET_I32] = "f32_reinterpret_i32",
    [WOP_F64_REINTERPRET_I64] = "f64_reinterpret_i64",
    [WOP_I32_EXTEND8_S] = "i32_extend8_s",
    [WOP_I32_EXTEND16_S] = "i32_extend16_s",
    [WOP_I64_EXTEND8_S] = "i64_extend8_s",
    [WOP_I64_EXTEND16_S] = "i64_extend16_s",
    [WOP_I64_EXTEND32_S] = "i64_extend32_s",
    [WOP_REF_NULL] = "ref_null",
    [WOP_REF_IS_NULL] = "ref_is_null",
    [WOP_REF_FUNC] = "ref_func",
    [WOP_PREFIX_FC] = "prefix_fc",
};
/* minimal decimal formatting for the dump (freestanding, no printf) */
static void wd_num(wdump *d, char *buf, uint64_t v) {
  char tmp[24];
  int i = 0;
  char *p = buf;
  if (!v)
    tmp[i++] = '0';
  while (v) {
    tmp[i++] = (char)('0' + (v % 10));
    v /= 10;
  }
  while (i--)
    *p++ = tmp[i];
  *p = 0;
  d->puts(d->ctx, buf);
}

static void wd_str(wdump *d, const char *s) { d->puts(d->ctx, s); }

void wasm_instance_dump_ir(wasm_instance *in, uint32_t funcidx, wdump *d) {
  char buf[24];
  if (funcidx < in->m->nimp_funcs || !in->cbs[funcidx].ops) {
    wd_str(d, "  (imported or not compiled)\n");
    return;
  }
  const wcallobj *cb = &in->cbs[funcidx];
  wd_str(d, "  params ");
  wd_num(d, buf, cb->nparams);
  wd_str(d, " locals+ ");
  wd_num(d, buf, cb->nlocals_extra);
  wd_str(d, " results ");
  wd_num(d, buf, cb->nresults);
  wd_str(d, " maxstack ");
  wd_num(d, buf, cb->maxstack);
  wd_str(d, "\n");
  const wslot *s = cb->entry;
  const uint8_t *ops = cb->ops;
  for (uint32_t i = 0;; i++) {
    uint8_t o = ops[i];
    const char *nm = (o <= WOP_REF_FUNC) ? wop_names[o] : "?";
    wd_str(d, "  ");
    wd_num(d, buf, i);
    wd_str(d, " ");
    wd_str(d, nm);
    wd_str(d, " a=");
    wd_num(d, buf, s->a);
    wd_str(d, " b=");
    wd_num(d, buf, s->b);
    wd_str(d, "\n");
    if (o == WOP_END)
      break;
    s++;
  }
}

} // namespace wasm
} // namespace moos
