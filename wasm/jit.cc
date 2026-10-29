/* wasm/jit.c — shared JIT compiler (arch-independent).
 *
 * Translates the interpreter's pre-resolved slot IR (wasm.h; built by
 * compile_walk — the same control-flow/height bookkeeping, no
 * duplicated validation) into native code through the arch backend's
 * wja_* emit helpers (link-time table/helper set; wasm/jit.h).
 *
 * Value model: wasm locals/operands live in the shared slot pool at
 * fb-relative offsets (identical to the interpreter, so both engines
 * interoperate freely — a JIT frame is pushed by the very same
 * wasm_frame_push). The top WJ_NROP operands and the first WJ_NLOC
 * locals are cached in registers; the cache is flushed and cleared at
 * labels, calls and helper sites (an intra-basic-block cache —
 * simple and correct). i32 values are kept ZERO-EXTENDED everywhere
 * (all 32-bit arm64 ops clear the upper half), so registers and pool
 * slots always agree.
 *
 * Anything not worth inlining (tables, bulk memory, conversions, fp
 * min/max, globals, ...) is a wrapper call into the interpreter's
 * own handler (wj_slotop) — semantics are shared, never duplicated.
 * Functions that cannot be translated (huge frames, branch out of
 * range, out of memory) fall back to the interpreter (cb->jit stays
 * NULL and the slot stream runs as before).
 */
#include "jit.hh"

#include <stddef.h>

namespace moos {
namespace wasm {

/* frame-size cap: slot addressing uses ldr/str immediates scaled by 8
 * (imm12 -> 32760 bytes); bigger frames fall back to the interpreter */
enum { WJ_MAX_FRAME_SLOTS = 4095 };
/* br_table arms above this count go through the wj_br_table helper
 * instead of an inline compare chain */
enum { WJ_BRT_INLINE = 4 };

/* ------------------------------------------------------- code buffer */

static int jgrow(struct wjit *j) {
  uint32_t ncap = j->cap ? j->cap * 2 : 1024;
  uint32_t *nb = (uint32_t *)j->al->alloc(j->al->ctx, ncap * sizeof(uint32_t));
  if (!nb)
    return -1;
  if (j->buf) {
    for (uint32_t i = 0; i < j->len; i++)
      nb[i] = j->buf[i];
    j->al->free(j->al->ctx, j->buf);
  }
  j->buf = nb;
  j->cap = ncap;
  return 0;
}

void wj_put32(struct wjit *j, uint32_t insn) {
  if (j->len == j->cap && jgrow(j)) {
    j->oom = 1;
    return;
  }
  j->buf[j->len++] = insn;
}

uint32_t wj_label_new(struct wjit *j) {
  if (j->nlab == j->labcap) {
    uint32_t nc = j->labcap ? j->labcap * 2 : 256;
    uint32_t *nb = (uint32_t *)j->al->alloc(j->al->ctx, nc * sizeof(uint32_t));
    if (!nb)
      return 0;
    if (j->lab_at) {
      for (uint32_t i = 0; i < j->nlab; i++)
        nb[i] = j->lab_at[i];
      j->al->free(j->al->ctx, j->lab_at);
    }
    j->lab_at = nb;
    j->labcap = nc;
  }
  j->lab_at[j->nlab++] = 0xffffffffu; /* unbound */
  return j->nlab;                     /* labels start at 1 */
}

void wj_bind(struct wjit *j, uint32_t label) { j->lab_at[label - 1] = j->len; }

void wj_fixup(struct wjit *j, enum wjfix kind, uint32_t at, uint32_t label) {
  if (j->nfixups == j->fixcap) {
    uint32_t nc = j->fixcap ? j->fixcap * 2 : 256;
    struct wjit::wjfixup *nb = (struct wjit::wjfixup *)j->al->alloc(j->al->ctx, nc * sizeof(*nb));
    if (!nb) {
      j->oom = 1;
      return;
    }
    if (j->fixups) {
      for (uint32_t i = 0; i < j->nfixups; i++)
        nb[i] = j->fixups[i];
      j->al->free(j->al->ctx, j->fixups);
    }
    j->fixups = nb;
    j->fixcap = nc;
  }
  j->fixups[j->nfixups].at = at;
  j->fixups[j->nfixups].label = label;
  j->fixups[j->nfixups].kind = kind;
  j->nfixups++;
}

/* -------------------------------------------------- runtime helpers */

void wj_trap(wctx *t, int code) { t->trap = code; }

void wj_run(wctx *t, const wcallobj *cb) {
  ((void (*)(uint64_t *, wctx *))cb->jit->code)(t->fb, t);
}

/* call any callee (jit or interpreter) from generated code; the frame
 * is pushed by the shared wasm_frame_push; interpreted callees run as
 * a musttail chain whose resume slot plain-returns right here, jit
 * callees run nested and restore the frame themselves */
void wj_call(wctx *t, const wcallobj *cb) {
  int r = wasm_frame_push(t, cb, wasm_jit_resume_slot());
  if (r) {
    t->trap = r; /* frame_push only returns the code; stopcheck unwinds */
    return;
  }
  if (cb->jit) {
    wj_run(t, cb);
    return;
  }
  /* plain call: the interpreter keeps its own musttail chains; the
   * callee's op_ret GOes the resume slot, whose plain return lands
   * right back here (one C frame per cross-boundary call, bounded by
   * the frame guard) */
  cb->entry->fn(t, cb->entry);
}

void wj_call_indirect(wctx *t, uint32_t tableidx, uint32_t typeidx) {
  const wcallobj *tgt = wasm_call_indirect_resolve(t, tableidx, typeidx);
  if (!tgt)
    return; /* t->trap set */
  wj_call(t, tgt);
}

/* run one wrapper-callable interpreter handler on a fake slot: the
 * handler's musttail GO(pc->next) lands on the resume slot, whose
 * plain return unwinds the single C frame back into generated code.
 * The fake slot lives in this frame; handlers read every pc field
 * before their tail call (verified pattern in interp.c). */
void wj_slotop(wctx *t, void (*fn)(wctx *, const wslot *), uint32_t a,
               uint32_t b, uint32_t c, uint32_t d, const void *aux) {
  wslot s = {.fn = fn,
             .next = wasm_jit_resume_slot(),
             .aux = aux,
             .a = a,
             .b = b,
             .c = c,
             .d = d};
  fn(t, &s);
}

uint32_t wj_br_table(wctx *t, const wslot *pc, const wslot *base) {
  const wtarget *e = wasm_br_table_pick(t, pc);
  if (!e->keep)
    wasm_br_move(t, e->height, e->arity);
  return (uint32_t)(e->pc - base);
}

/* ------------------------------------------------ per-function state */

typedef struct {
  struct wjit *j;
  wcallobj *cb;       /* function under translation */
  const wslot *slots; /* slot stream base */
  uint32_t ns;
  uint32_t lo;        /* locals base offset (slots) */
  uint8_t *localtype; /* [lo] valtype per local index */
  uint32_t h;         /* current operand height */
  int32_t *regof;     /* [maxstack] cache reg or -1 */
  uint8_t *dirty;     /* [maxstack] */
  int freeops[WJ_NROP];
  int nfree;
  uint32_t *slot_label; /* [ns] label id or 0 */
  uint32_t unwind;      /* unwind epilogue label */
  int failed;
} wjc;

static uint32_t slot_off(const wjc *c, uint32_t depth) {
  return (c->lo + depth) * 8;
}

/* writeback dirty cached values + sync t->sp; keeps the mappings */
static void flush(wjc *c) {
  for (uint32_t d = 0; d < c->h; d++) {
    if (c->regof[d] >= 0 && c->dirty[d]) {
      wja_stslot(c->j, c->regof[d], slot_off(c, d), WJW_64);
      c->dirty[d] = 0;
    }
  }
  wja_set_sp(c->j, (c->lo + c->h) * 8);
}

/* flush + drop ALL cache mappings (labels, calls, helper sites):
 * the free list resets to the full cache; stale mappings above the
 * current height (branch transfers, dead code) must not leak regs */
static void flush_clear(wjc *c) {
  flush(c);
  for (uint32_t d = 0; d < c->cb->maxstack; d++)
    c->regof[d] = -1;
  c->nfree = WJ_NROP;
  for (int k = 0; k < WJ_NROP; k++)
    c->freeops[k] = WJ_ROP0 + k;
}

static int alloc_reg(wjc *c) {
  if (c->nfree)
    return c->freeops[--c->nfree];
  /* evict the bottom-most mapped depth (top-k keeps the hot top) */
  for (uint32_t d = 0; d < c->h; d++) {
    if (c->regof[d] >= 0) {
      if (c->dirty[d]) {
        wja_stslot(c->j, c->regof[d], slot_off(c, d), WJW_64);
        c->dirty[d] = 0;
      }
      int r = c->regof[d];
      c->regof[d] = -1;
      return r;
    }
  }
  c->failed = 1; /* more live values than cache regs: model violated */
  return WJ_ROP0;
}

static int get_input(wjc *c, uint32_t d) {
  if (c->regof[d] >= 0)
    return c->regof[d];
  int r = alloc_reg(c);
  if (c->failed)
    return r;
  wja_ldslot(c->j, r, slot_off(c, d), WJW_64);
  c->regof[d] = r;
  c->dirty[d] = 0; /* loaded == pool copy */
  return r;
}

/* value at depth d consumed: release its reg (no writeback) */
static void consume(wjc *c, uint32_t d) {
  if (c->regof[d] >= 0) {
    c->freeops[c->nfree++] = c->regof[d];
    c->regof[d] = -1;
  }
}

static void push_reg(wjc *c, int r) {
  c->regof[c->h] = r;
  c->dirty[c->h] = 1;
  c->h++;
}

static void replace_reg(wjc *c, uint32_t d, int r) {
  /* r is typically a just-consumed input's reg: it is on the free
   * list — remove it, or the next alloc hands it out again and
   * clobbers this (dirty) result */
  for (int k = 0; k < c->nfree; k++) {
    if (c->freeops[k] == r) {
      c->freeops[k] = c->freeops[--c->nfree];
      break;
    }
  }
  c->regof[d] = r;
  c->dirty[d] = 1;
}

static uint32_t label_for_slot(wjc *c, uint32_t idx) {
  if (idx >= c->ns) { /* can't happen: targets are in-stream */
    c->failed = 1;
    return 1;
  }
  if (!c->slot_label[idx]) {
    uint32_t l = wj_label_new(c->j);
    if (!l) {
      c->failed = 1;
      return 1;
    }
    c->slot_label[idx] = l;
  }
  return c->slot_label[idx];
}

/* ------------------------------------------------- branch transfers */

/* move the top `arity` values from the current top to depth dst
 * (heights[] invariant: branch transfers land exactly at the linear
 * height of the target slot); inline for small arities, the shared
 * wasm_br_move helper otherwise */
static void br_transfer(wjc *c, uint32_t dst_h, uint32_t arity) {
  uint32_t src = c->h;
  if (!arity || src == dst_h) {
    c->h = dst_h;
    if (src != dst_h)
      wja_set_sp(c->j, (c->lo + dst_h) * 8);
    return;
  }
  if (arity <= 2) {
    for (uint32_t k = 0; k < arity; k++) {
      wja_ldslot(c->j, WJ_RS0, slot_off(c, src - arity + k), WJW_64);
      wja_stslot(c->j, WJ_RS0, slot_off(c, dst_h - arity + k), WJW_64);
    }
    wja_set_sp(c->j, (c->lo + dst_h) * 8);
  } else {
    wja_arg_reg(c->j, 0, WJ_RT);
    wja_arg_imm(c->j, 1, c->lo + dst_h - arity); /* fb-relative */
    wja_arg_imm(c->j, 2, arity);
    wja_bl(c->j, (const void *)(uintptr_t)wasm_br_move);
  }
  c->h = dst_h;
}

/* ------------------------------------------------------- emit glue */

static void emit_const(wjc *c, uint64_t val, enum wjw w) {
  int r = alloc_reg(c);
  if (c->failed)
    return;
  wja_imm(c->j, r, val, w);
  push_reg(c, r);
}

static void emit_local_get(wjc *c, uint32_t idx) {
  int r = alloc_reg(c);
  if (c->failed)
    return;
  if (idx < WJ_NLOC)
    wja_mov(c->j, r, WJ_RLOC0 + (int)idx, WJW_64);
  else
    wja_ldslot(c->j, r, idx * 8, WJW_64);
  push_reg(c, r);
}

static void emit_local_set(wjc *c, uint32_t idx, int tee) {
  int r = get_input(c, c->h - 1);
  if (c->failed)
    return;
  if (!tee)
    consume(c, c->h - 1);
  if (idx < WJ_NLOC) {
    enum wjw w = (c->localtype[idx] == WT_I32 || c->localtype[idx] == WT_F32)
                     ? WJW_32
                     : WJW_64;
    wja_mov(c->j, WJ_RLOC0 + (int)idx, r, w); /* mov w clears upper */
  } else {
    wja_stslot(c->j, r, idx * 8, WJW_64);
  }
  if (!tee)
    c->h--;
}

/* div/rem with inline trap checks (INT_MIN % -1 == 0 falls out of
 * sdiv+msub on arm64) */
static int emit_divrem(wjc *c, uint8_t op) {
  enum wjw w;
  enum wjop dop;
  switch (op) {
  case WOP_I32_DIV_S:
    w = WJW_32, dop = WJO_DIVS;
    break;
  case WOP_I32_DIV_U:
    w = WJW_32, dop = WJO_DIVU;
    break;
  case WOP_I32_REM_S:
    w = WJW_32, dop = WJO_REMS;
    break;
  case WOP_I32_REM_U:
    w = WJW_32, dop = WJO_REMU;
    break;
  case WOP_I64_DIV_S:
    w = WJW_64, dop = WJO_DIVS;
    break;
  case WOP_I64_DIV_U:
    w = WJW_64, dop = WJO_DIVU;
    break;
  case WOP_I64_REM_S:
    w = WJW_64, dop = WJO_REMS;
    break;
  case WOP_I64_REM_U:
    w = WJW_64, dop = WJO_REMU;
    break;
  default:
    return 0;
  }
  int ra = get_input(c, c->h - 2);
  int rb = get_input(c, c->h - 1);
  if (c->failed)
    return 1;
  uint32_t tz = wj_label_new(c->j);
  uint32_t done = wj_label_new(c->j);
  if (!tz || !done) {
    c->failed = 1;
    return 1;
  }
  wja_bz(c->j, rb, w, tz);
  if (dop == WJO_DIVS) {
    uint32_t to = wj_label_new(c->j), ok = wj_label_new(c->j);
    if (!to || !ok) {
      c->failed = 1;
      return 1;
    }
    wja_cmp_imm(c->j, ra, w == WJW_32 ? 0x80000000u : 0x8000000000000000u, w);
    wja_bcond(c->j, WJCC_NE, ok);
    wja_cmp_imm(c->j, rb, w == WJW_32 ? 0xffffffffu : 0xffffffffffffffffu, w);
    wja_bcond(c->j, WJCC_EQ, to);
    wj_bind(c->j, ok);
    wja_alu(c->j, dop, ra, ra, rb, w);
    wja_b(c->j, done); /* trap stubs are inline: skip over them */
    wj_bind(c->j, tz);
    wja_trapstub(c->j, WTRAP_DIV_ZERO, c->unwind);
    wj_bind(c->j, to);
    wja_trapstub(c->j, WTRAP_INT_OVERFLOW, c->unwind);
    wj_bind(c->j, done);
  } else {
    wja_alu(c->j, dop, ra, ra, rb, w);
    wja_b(c->j, done);
    wj_bind(c->j, tz);
    wja_trapstub(c->j, WTRAP_DIV_ZERO, c->unwind);
    wj_bind(c->j, done);
  }
  consume(c, c->h - 1);
  consume(c, c->h - 2);
  c->h--;
  replace_reg(c, c->h - 1, ra);
  return 1;
}

/* integer alu/comparison/extension inline dispatch */
static int alu_inline(wjc *c, uint8_t op) {
  enum wjw w;
  enum wjop aop;
  int cmp_cc = -1;
  switch (op) {
  case WOP_I32_ADD:
    w = WJW_32, aop = WJO_ADD;
    break;
  case WOP_I64_ADD:
    w = WJW_64, aop = WJO_ADD;
    break;
  case WOP_I32_SUB:
    w = WJW_32, aop = WJO_SUB;
    break;
  case WOP_I64_SUB:
    w = WJW_64, aop = WJO_SUB;
    break;
  case WOP_I32_MUL:
    w = WJW_32, aop = WJO_MUL;
    break;
  case WOP_I64_MUL:
    w = WJW_64, aop = WJO_MUL;
    break;
  case WOP_I32_AND:
    w = WJW_32, aop = WJO_AND;
    break;
  case WOP_I64_AND:
    w = WJW_64, aop = WJO_AND;
    break;
  case WOP_I32_OR:
    w = WJW_32, aop = WJO_OR;
    break;
  case WOP_I64_OR:
    w = WJW_64, aop = WJO_OR;
    break;
  case WOP_I32_XOR:
    w = WJW_32, aop = WJO_XOR;
    break;
  case WOP_I64_XOR:
    w = WJW_64, aop = WJO_XOR;
    break;
  case WOP_I32_SHL:
    w = WJW_32, aop = WJO_SHL;
    break;
  case WOP_I64_SHL:
    w = WJW_64, aop = WJO_SHL;
    break;
  case WOP_I32_SHR_S:
    w = WJW_32, aop = WJO_SHRS;
    break;
  case WOP_I64_SHR_S:
    w = WJW_64, aop = WJO_SHRS;
    break;
  case WOP_I32_SHR_U:
    w = WJW_32, aop = WJO_SHRU;
    break;
  case WOP_I64_SHR_U:
    w = WJW_64, aop = WJO_SHRU;
    break;
  case WOP_I32_ROTL:
    w = WJW_32, aop = WJO_ROTL;
    break;
  case WOP_I64_ROTL:
    w = WJW_64, aop = WJO_ROTL;
    break;
  case WOP_I32_ROTR:
    w = WJW_32, aop = WJO_ROTR;
    break;
  case WOP_I64_ROTR:
    w = WJW_64, aop = WJO_ROTR;
    break;
  case WOP_I32_CLZ:
    w = WJW_32, aop = WJO_CLZ;
    break;
  case WOP_I64_CLZ:
    w = WJW_64, aop = WJO_CLZ;
    break;
  case WOP_I32_CTZ:
    w = WJW_32, aop = WJO_CTZ;
    break;
  case WOP_I64_CTZ:
    w = WJW_64, aop = WJO_CTZ;
    break;
  case WOP_I32_EQZ:
  case WOP_I64_EQZ: {
    w = op == WOP_I32_EQZ ? WJW_32 : WJW_64;
    int r = get_input(c, c->h - 1);
    if (c->failed)
      return 1;
    int d = alloc_reg(c);
    wja_eqz(c->j, d, r, w);
    consume(c, c->h - 1);
    replace_reg(c, c->h - 1, d);
    return 1;
  }
  case WOP_I32_EQ:
    cmp_cc = WJCC_EQ, w = WJW_32;
    break;
  case WOP_I32_NE:
    cmp_cc = WJCC_NE, w = WJW_32;
    break;
  case WOP_I32_LT_S:
    cmp_cc = WJCC_LT_S, w = WJW_32;
    break;
  case WOP_I32_LT_U:
    cmp_cc = WJCC_LT_U, w = WJW_32;
    break;
  case WOP_I32_GT_S:
    cmp_cc = WJCC_GT_S, w = WJW_32;
    break;
  case WOP_I32_GT_U:
    cmp_cc = WJCC_GT_U, w = WJW_32;
    break;
  case WOP_I32_LE_S:
    cmp_cc = WJCC_LE_S, w = WJW_32;
    break;
  case WOP_I32_LE_U:
    cmp_cc = WJCC_LE_U, w = WJW_32;
    break;
  case WOP_I32_GE_S:
    cmp_cc = WJCC_GE_S, w = WJW_32;
    break;
  case WOP_I32_GE_U:
    cmp_cc = WJCC_GE_U, w = WJW_32;
    break;
  case WOP_I64_EQ:
    cmp_cc = WJCC_EQ, w = WJW_64;
    break;
  case WOP_I64_NE:
    cmp_cc = WJCC_NE, w = WJW_64;
    break;
  case WOP_I64_LT_S:
    cmp_cc = WJCC_LT_S, w = WJW_64;
    break;
  case WOP_I64_LT_U:
    cmp_cc = WJCC_LT_U, w = WJW_64;
    break;
  case WOP_I64_GT_S:
    cmp_cc = WJCC_GT_S, w = WJW_64;
    break;
  case WOP_I64_GT_U:
    cmp_cc = WJCC_GT_U, w = WJW_64;
    break;
  case WOP_I64_LE_S:
    cmp_cc = WJCC_LE_S, w = WJW_64;
    break;
  case WOP_I64_LE_U:
    cmp_cc = WJCC_LE_U, w = WJW_64;
    break;
  case WOP_I64_GE_S:
    cmp_cc = WJCC_GE_S, w = WJW_64;
    break;
  case WOP_I64_GE_U:
    cmp_cc = WJCC_GE_U, w = WJW_64;
    break;
  case WOP_I32_WRAP_I64:
    w = WJW_32, aop = WJO_WRAP;
    break;
  case WOP_I64_EXTEND_I32_S:
    w = WJW_64, aop = WJO_EXT32;
    break;
  case WOP_I64_EXTEND_I32_U:
    w = WJW_64, aop = WJO_ZEXT;
    break;
  case WOP_I32_EXTEND8_S:
    w = WJW_32, aop = WJO_EXT8;
    break;
  case WOP_I32_EXTEND16_S:
    w = WJW_32, aop = WJO_EXT16;
    break;
  case WOP_I64_EXTEND8_S:
    w = WJW_64, aop = WJO_EXT8;
    break;
  case WOP_I64_EXTEND16_S:
    w = WJW_64, aop = WJO_EXT16;
    break;
  case WOP_I64_EXTEND32_S:
    w = WJW_64, aop = WJO_EXT32;
    break;
  default:
    return 0;
  }
  if (cmp_cc >= 0) {
    int ra = get_input(c, c->h - 2);
    int rb = get_input(c, c->h - 1);
    if (c->failed)
      return 1;
    int d = alloc_reg(c);
    wja_setcc(c->j, (enum wjcc)cmp_cc, d, ra, rb, w);
    consume(c, c->h - 1);
    consume(c, c->h - 2);
    c->h--;
    replace_reg(c, c->h - 1, d);
    return 1;
  }
  /* binary alu / unary (clz/ctz/extend) */
  if (aop == WJO_CLZ || aop == WJO_CTZ || aop == WJO_EXT8 || aop == WJO_EXT16 ||
      aop == WJO_EXT32 || aop == WJO_ZEXT || aop == WJO_WRAP) {
    int ra = get_input(c, c->h - 1);
    if (c->failed)
      return 1;
    wja_alu(c->j, aop, ra, ra, 0, w); /* in place */
    c->dirty[c->h - 1] = 1;
    return 1;
  }
  int ra = get_input(c, c->h - 2);
  int rb = get_input(c, c->h - 1);
  if (c->failed)
    return 1;
  wja_alu(c->j, aop, ra, ra, rb, w); /* dst = ra (value consumed) */
  consume(c, c->h - 1);
  consume(c, c->h - 2);
  c->h--;
  replace_reg(c, c->h - 1, ra);
  return 1;
}

/* fp inline ops: operands/results travel through pool slots (fp
 * values are never cached in the integer cache) */
static int fp_inline(wjc *c, uint8_t op) {
  int is64;
  enum wjfop fop = WJF_ADD;
  int cmp = 0;
  enum wjfcc fcc = WJFCC_EQ;
  switch (op) {
  case WOP_F32_ADD:
    is64 = 0, fop = WJF_ADD;
    break;
  case WOP_F32_SUB:
    is64 = 0, fop = WJF_SUB;
    break;
  case WOP_F32_MUL:
    is64 = 0, fop = WJF_MUL;
    break;
  case WOP_F32_DIV:
    is64 = 0, fop = WJF_DIV;
    break;
  case WOP_F64_ADD:
    is64 = 1, fop = WJF_ADD;
    break;
  case WOP_F64_SUB:
    is64 = 1, fop = WJF_SUB;
    break;
  case WOP_F64_MUL:
    is64 = 1, fop = WJF_MUL;
    break;
  case WOP_F64_DIV:
    is64 = 1, fop = WJF_DIV;
    break;
  case WOP_F32_SQRT:
    is64 = 0, fop = WJF_SQRT;
    goto un;
  case WOP_F64_SQRT:
    is64 = 1, fop = WJF_SQRT;
    goto un;
  case WOP_F32_ABS:
    is64 = 0, fop = WJF_ABS;
    goto un;
  case WOP_F64_ABS:
    is64 = 1, fop = WJF_ABS;
    goto un;
  case WOP_F32_NEG:
    is64 = 0, fop = WJF_NEG;
    goto un;
  case WOP_F64_NEG:
    is64 = 1, fop = WJF_NEG;
    goto un;
#if WASM_JIT_FP_ROUND_INLINE
  case WOP_F32_CEIL:
    is64 = 0, fop = WJF_CEIL;
    goto un;
  case WOP_F64_CEIL:
    is64 = 1, fop = WJF_CEIL;
    goto un;
  case WOP_F32_FLOOR:
    is64 = 0, fop = WJF_FLOOR;
    goto un;
  case WOP_F64_FLOOR:
    is64 = 1, fop = WJF_FLOOR;
    goto un;
  case WOP_F32_TRUNC:
    is64 = 0, fop = WJF_TRUNC;
    goto un;
  case WOP_F64_TRUNC:
    is64 = 1, fop = WJF_TRUNC;
    goto un;
  case WOP_F32_NEAREST:
    is64 = 0, fop = WJF_NEAREST;
    goto un;
  case WOP_F64_NEAREST:
    is64 = 1, fop = WJF_NEAREST;
    goto un;
#else
    /* backends without a hardware fp->fp rounding insn (rv64) have no
     * inline lowering; fall through to the interpreter wrapper */
#endif
  case WOP_F32_COPYSIGN:
  case WOP_F64_COPYSIGN: {
    is64 = (op == WOP_F64_COPYSIGN);
    flush(c); /* inputs may sit in int-cache regs (const bits) */
    wja_fldslot(c->j, WJ_V0, slot_off(c, c->h - 2), is64);
    wja_fldslot(c->j, WJ_V1, slot_off(c, c->h - 1), is64);
    wja_fcopysign(c->j, WJ_V2, WJ_V0, WJ_V1, is64);
    wja_fstslot(c->j, WJ_V2, slot_off(c, c->h - 2), is64);
    /* the pool slot changed: any cached mapping for it is stale */
    consume(c, c->h - 1);
    consume(c, c->h - 2);
    c->h--;
    return 1;
  }
  case WOP_F32_EQ:
    is64 = 0, cmp = 1, fcc = WJFCC_EQ;
    break;
  case WOP_F32_NE:
    is64 = 0, cmp = 1, fcc = WJFCC_NE;
    break;
  case WOP_F32_LT:
    is64 = 0, cmp = 1, fcc = WJFCC_LT;
    break;
  case WOP_F32_GT:
    is64 = 0, cmp = 1, fcc = WJFCC_GT;
    break;
  case WOP_F32_LE:
    is64 = 0, cmp = 1, fcc = WJFCC_LE;
    break;
  case WOP_F32_GE:
    is64 = 0, cmp = 1, fcc = WJFCC_GE;
    break;
  case WOP_F64_EQ:
    is64 = 1, cmp = 1, fcc = WJFCC_EQ;
    break;
  case WOP_F64_NE:
    is64 = 1, cmp = 1, fcc = WJFCC_NE;
    break;
  case WOP_F64_LT:
    is64 = 1, cmp = 1, fcc = WJFCC_LT;
    break;
  case WOP_F64_GT:
    is64 = 1, cmp = 1, fcc = WJFCC_GT;
    break;
  case WOP_F64_LE:
    is64 = 1, cmp = 1, fcc = WJFCC_LE;
    break;
  case WOP_F64_GE:
    is64 = 1, cmp = 1, fcc = WJFCC_GE;
    break;
  default:
    return 0;
  }
  if (cmp) {
    flush(c);
    wja_fldslot(c->j, WJ_V0, slot_off(c, c->h - 2), is64);
    wja_fldslot(c->j, WJ_V1, slot_off(c, c->h - 1), is64);
    int d = alloc_reg(c);
    if (c->failed)
      return 1;
    wja_fsetcc(c->j, fcc, d, WJ_V0, WJ_V1, is64);
    consume(c, c->h - 1);
    c->h--;
    replace_reg(c, c->h - 1, d); /* i32 result enters the cache */
    return 1;
  }
  flush(c);
  wja_fldslot(c->j, WJ_V0, slot_off(c, c->h - 2), is64);
  wja_fldslot(c->j, WJ_V1, slot_off(c, c->h - 1), is64);
  wja_fbin(c->j, fop, WJ_V2, WJ_V0, WJ_V1, is64);
  wja_fstslot(c->j, WJ_V2, slot_off(c, c->h - 2), is64);
  /* the pool slot changed: any cached mapping for it is stale */
  consume(c, c->h - 1);
  consume(c, c->h - 2);
  c->h--;
  return 1;
un:
  flush(c);
  wja_fldslot(c->j, WJ_V0, slot_off(c, c->h - 1), is64);
  wja_fun(c->j, fop, WJ_V1, WJ_V0, is64);
  wja_fstslot(c->j, WJ_V1, slot_off(c, c->h - 1), is64);
  consume(c, c->h - 1); /* same: drop the stale mapping */
  return 1;
}

/* guest load/store with inline bounds check */
static int mem_inline(wjc *c, uint8_t op, uint32_t off) {
  enum wjmem mop = (enum wjmem)0;
  uint32_t size = 0;
  int is_store = 0;
  switch (op) {
  case WOP_I32_LOAD:
    mop = WJM_LD32, size = 4;
    break;
  case WOP_I64_LOAD:
    mop = WJM_LD64, size = 8;
    break;
  case WOP_F32_LOAD:
    mop = WJM_LDF32, size = 4;
    break;
  case WOP_F64_LOAD:
    mop = WJM_LDF64, size = 8;
    break;
  case WOP_I32_LOAD8_S:
    mop = WJM_LD8S32, size = 1;
    break;
  case WOP_I32_LOAD8_U:
    mop = WJM_LD8U32, size = 1;
    break;
  case WOP_I32_LOAD16_S:
    mop = WJM_LD16S32, size = 2;
    break;
  case WOP_I32_LOAD16_U:
    mop = WJM_LD16U32, size = 2;
    break;
  case WOP_I64_LOAD8_S:
    mop = WJM_LD8S64, size = 1;
    break;
  case WOP_I64_LOAD8_U:
    mop = WJM_LD8U64, size = 1;
    break;
  case WOP_I64_LOAD16_S:
    mop = WJM_LD16S64, size = 2;
    break;
  case WOP_I64_LOAD16_U:
    mop = WJM_LD16U64, size = 2;
    break;
  case WOP_I64_LOAD32_S:
    mop = WJM_LD32S64, size = 4;
    break;
  case WOP_I64_LOAD32_U:
    mop = WJM_LD32U64, size = 4;
    break;
  case WOP_I32_STORE:
    mop = WJM_ST32, size = 4, is_store = 1;
    break;
  case WOP_I64_STORE:
    mop = WJM_ST64, size = 8, is_store = 1;
    break;
  case WOP_F32_STORE:
    mop = WJM_STF32, size = 4, is_store = 1;
    break;
  case WOP_F64_STORE:
    mop = WJM_STF64, size = 8, is_store = 1;
    break;
  case WOP_I32_STORE8:
    mop = WJM_ST8, size = 1, is_store = 1;
    break;
  case WOP_I32_STORE16:
    mop = WJM_ST16, size = 2, is_store = 1;
    break;
  case WOP_I64_STORE8:
    mop = WJM_ST8, size = 1, is_store = 1;
    break;
  case WOP_I64_STORE16:
    mop = WJM_ST16, size = 2, is_store = 1;
    break;
  case WOP_I64_STORE32:
    mop = WJM_ST32, size = 4, is_store = 1;
    break;
  default:
    return 0;
  }
  int is_fp = (mop == WJM_LDF32 || mop == WJM_LDF64 || mop == WJM_STF32 ||
               mop == WJM_STF64);
  if (is_fp)
    flush(c); /* fp values travel through the pool */
  if (is_store) {
    int ra = get_input(c, c->h - 2); /* address */
    int rv = get_input(c, c->h - 1); /* value (int ops only for fp
                                        stores via pool) */
    if (c->failed)
      return 1;
    uint32_t trap = wj_label_new(c->j);
    uint32_t ok = wj_label_new(c->j);
    if (!trap || !ok) {
      c->failed = 1;
      return 1;
    }
    wja_gaddr(c->j, WJ_RS0, ra, off);
    wja_bnds(c->j, WJ_RS0, size, trap);
    if (is_fp) {
      wja_fldslot(c->j, WJ_V0, slot_off(c, c->h - 1), mop == WJM_STF64);
      wja_gstore(c->j, mop, WJ_V0, WJ_RS0);
    } else {
      wja_gstore(c->j, mop, rv, WJ_RS0);
    }
    wja_b(c->j, ok); /* trap stub is inline: skip over it */
    wj_bind(c->j, trap);
    wja_trapstub(c->j, WTRAP_OOB_MEMORY, c->unwind);
    wj_bind(c->j, ok);
    consume(c, c->h - 1);
    consume(c, c->h - 2);
    c->h -= 2;
  } else {
    /* peek-replace: the address slot becomes the value */
    int ra = get_input(c, c->h - 1);
    if (c->failed)
      return 1;
    uint32_t trap = wj_label_new(c->j);
    uint32_t ok = wj_label_new(c->j);
    if (!trap || !ok) {
      c->failed = 1;
      return 1;
    }
    wja_gaddr(c->j, WJ_RS0, ra, off);
    wja_bnds(c->j, WJ_RS0, size, trap);
    if (is_fp) {
      wja_gload(c->j, mop, WJ_V0, WJ_RS0);
      consume(c, c->h - 1); /* value replaced; no writeback */
      wja_fstslot(c->j, WJ_V0, slot_off(c, c->h - 1), mop == WJM_LDF64);
    } else {
      wja_gload(c->j, mop, ra, WJ_RS0); /* result replaces address */
      c->dirty[c->h - 1] = 1;
    }
    wja_b(c->j, ok); /* trap stub is inline: skip over it */
    wj_bind(c->j, trap);
    wja_trapstub(c->j, WTRAP_OOB_MEMORY, c->unwind);
    wj_bind(c->j, ok);
  }
  return 1;
}

/* generic wrapper: run the interpreter handler for this slot */
static void emit_wrapper(wjc *c, const wslot *s) {
  flush_clear(c);
  wja_arg_reg(c->j, 0, WJ_RT);
  wja_arg_imm(c->j, 1, (uintptr_t)(void *)s->fn);
  wja_arg_imm(c->j, 2, s->a);
  wja_arg_imm(c->j, 3, s->b);
  wja_arg_imm(c->j, 4, s->c);
  wja_arg_imm(c->j, 5, s->d);
  wja_arg_imm(c->j, 6, (uintptr_t)s->aux);
  wja_bl(c->j, (const void *)(uintptr_t)wj_slotop);
  wja_reload_mem(c->j);
  wja_stopcheck(c->j, c->unwind);
}

/* ------------------------------------------------------ translator */

static int translate(wjc *c) {
  struct wjit *j = c->j;
  const wslot *slots = c->slots;
  const uint32_t *hts = c->cb->heights;
  const uint8_t *ops = c->cb->ops;

  wja_prologue(j);
  /* pinned locals: params from the frame, extras zeroed */
  for (uint32_t i = 0; i < WJ_NLOC && i < c->lo; i++) {
    if (i < c->cb->nparams)
      wja_ldslot(j, WJ_RLOC0 + (int)i, i * 8, WJW_64);
    else
      wja_zero(j, WJ_RLOC0 + (int)i);
  }
  wj_bind(j, label_for_slot(c, 0));

  for (uint32_t i = 0; i < c->ns && !c->failed && !j->oom; i++) {
    const wslot *s = &slots[i];
    if (hts[i] > c->cb->maxstack || !c->cb->reach[i])
      continue;    /* dead code (unreachable-typed): never executed */
    c->h = hts[i]; /* authoritative at every slot */
    if (c->slot_label[i]) {
      flush_clear(c);
      wj_bind(j, c->slot_label[i]);
    }

    if (s->fn == op_br || s->fn == op_br_ret) {
      uint32_t tgt = (uint32_t)((const wslot *)s->aux - slots);
      flush_clear(c);
      c->h = hts[i];
      /* br_ret: the interp "keeps" the values and lets op_ret read
       * the top n; here the target label entry would resync sp to
       * the (lower) recorded height, so move the top nresults to the
       * target height exactly like a normal br */
      br_transfer(c, hts[tgt], s->fn == op_br ? s->b : c->cb->nresults);
      wja_b(j, label_for_slot(c, tgt));
      continue;
    }
    if (s->fn == op_br_if || s->fn == op_br_if_ret) {
      uint32_t tgt = (uint32_t)((const wslot *)s->aux - slots);
      int cond = get_input(c, c->h - 1);
      consume(c, c->h - 1);
      c->h--;
      flush_clear(c);
      if (s->fn == op_br_if) {
        uint32_t skip = wj_label_new(j);
        if (!skip) {
          c->failed = 1;
          continue;
        }
        wja_bz(j, cond, WJW_32, skip);
        br_transfer(c, hts[tgt], s->b);
        wja_b(j, label_for_slot(c, tgt));
        wj_bind(j, skip);
      } else { /* br_if_ret: taken -> func end (top nresults read) */
        uint32_t skip = wj_label_new(j);
        if (!skip) {
          c->failed = 1;
          continue;
        }
        wja_bz(j, cond, WJW_32, skip);
        br_transfer(c, hts[tgt], c->cb->nresults);
        wja_b(j, label_for_slot(c, tgt));
        wj_bind(j, skip);
      }
      continue;
    }
    if (s->fn == op_br_table) {
      const wtarget *tab = (const wtarget *)s->aux;
      uint32_t n = s->a;
      uint32_t h0 = c->h - 1; /* after popping the index */
      int idx = get_input(c, c->h - 1);
      /* the helper path pops the index from the POOL at runtime: mark
       * it dirty so the flush writes the register back; the inline
       * path compares the register itself (flush stores it too, but
       * the value stays in the reg for the cmp chain) */
      c->dirty[c->h - 1] = 1;
      flush_clear(c);
      if (n <= WJ_BRT_INLINE) {
        for (uint32_t k = 0; k <= n; k++) {
          uint32_t tidx = (uint32_t)(tab[k].pc - slots);
          if (k < n) {
            uint32_t skip = wj_label_new(j);
            if (!skip) {
              c->failed = 1;
              break;
            }
            wja_cmp_imm(j, idx, k, WJW_32);
            wja_bcond(j, WJCC_NE, skip);
            c->h = h0;
            if (!tab[k].keep)
              br_transfer(c, hts[tidx], tab[k].arity);
            wja_b(j, label_for_slot(c, tidx));
            wj_bind(j, skip);
          } else { /* default arm */
            c->h = h0;
            if (!tab[k].keep)
              br_transfer(c, hts[tidx], tab[k].arity);
            wja_b(j, label_for_slot(c, tidx));
          }
        }
      } else {
        wja_arg_reg(j, 0, WJ_RT);
        wja_arg_imm(j, 1, (uintptr_t)s);
        wja_arg_imm(j, 2, (uintptr_t)slots);
        wja_bl(j, (const void *)(uintptr_t)wj_br_table);
        /* chosen slot index in w0: compare chain to labels */
        for (uint32_t k = 0; k <= n; k++) {
          /* the helper returns the TARGET SLOT INDEX, not the arm
           * number: compare against tidx itself */
          uint32_t tidx = (uint32_t)(tab[k].pc - slots);
          wja_cmp_imm(j, WJ_RS0, tidx, WJW_32); /* return value in x0 */
          wja_bcond(j, WJCC_EQ, label_for_slot(c, tidx));
        }
      }
      continue;
    }
    if (s->fn == op_if) {
      uint32_t tgt = (uint32_t)((const wslot *)s->aux - slots);
      int cond = get_input(c, c->h - 1);
      consume(c, c->h - 1);
      c->h--;
      flush_clear(c);
      wja_bz(j, cond, WJW_32, label_for_slot(c, tgt));
      continue;
    }
    if (s->fn == op_call) {
      flush_clear(c);
      wja_arg_reg(j, 0, WJ_RT);
      wja_arg_imm(j, 1, (uintptr_t)s->aux);
      wja_bl(j, (const void *)(uintptr_t)wj_call);
      wja_reload_mem(j);
      wja_stopcheck(j, c->unwind);
      c->h = hts[i + 1 < c->ns ? i + 1 : i];
      continue;
    }
    if (s->fn == op_call_indirect) {
      flush_clear(c);
      wja_arg_reg(j, 0, WJ_RT);
      wja_arg_imm(j, 1, s->a);
      wja_arg_imm(j, 2, s->c);
      wja_bl(j, (const void *)(uintptr_t)wj_call_indirect);
      wja_reload_mem(j);
      wja_stopcheck(j, c->unwind);
      c->h = hts[i + 1 < c->ns ? i + 1 : i];
      continue;
    }
    if (s->fn == op_ret) {
      flush(c);
      wja_epilogue_ret(j, c->cb->nresults);
      continue;
    }

    /* linear ops, dispatched on the recorded wasm opcode */
    switch (ops[i]) {
    case WOP_NOP:
    case WOP_I32_REINTERPRET_F32:
    case WOP_I64_REINTERPRET_F64:
    case WOP_F32_REINTERPRET_I32:
    case WOP_F64_REINTERPRET_I64:
      break; /* bit-identical in slots: no code */
    case WOP_UNREACHABLE:
      wja_trapstub(j, WTRAP_UNREACHABLE, c->unwind);
      break;
    case WOP_DROP:
      consume(c, c->h - 1);
      c->h--;
      break;
    case WOP_SELECT:
    case WOP_SELECT_T: {
      int cond = get_input(c, c->h - 1);
      int b = get_input(c, c->h - 2);
      int a = get_input(c, c->h - 3);
      if (c->failed)
        break;
      consume(c, c->h - 1);
      consume(c, c->h - 2);
      wja_csel(j, a, a, b, cond); /* dst = a's reg */
      c->h -= 2;
      replace_reg(c, c->h - 1, a);
      break;
    }
    case WOP_I32_CONST:
    case WOP_F32_CONST:
      emit_const(c, s->a, WJW_32);
      break;
    case WOP_I64_CONST:
    case WOP_F64_CONST:
      emit_const(c, (uint64_t)s->a | (uint64_t)s->b << 32, WJW_64);
      break;
    case WOP_REF_NULL:
      emit_const(c, 0, WJW_64);
      break;
    case WOP_LOCAL_GET:
      emit_local_get(c, s->a);
      break;
    case WOP_LOCAL_SET:
      emit_local_set(c, s->a, 0);
      break;
    case WOP_LOCAL_TEE:
      emit_local_set(c, s->a, 1);
      break;
    case WOP_REF_IS_NULL: {
      int r = get_input(c, c->h - 1);
      if (c->failed)
        break;
      wja_eqz(j, r, r, WJW_64);
      c->dirty[c->h - 1] = 1;
      break;
    }
    default:
      if (emit_divrem(c, ops[i]))
        break;
      if (alu_inline(c, ops[i]))
        break;
      if (fp_inline(c, ops[i]))
        break;
      if (mem_inline(c, ops[i], s->a))
        break;
      emit_wrapper(c, s); /* everything else: interpreter handler */
      c->h = hts[i + 1 < c->ns ? i + 1 : i];
      break;
    }
  }
  if (c->failed || j->oom)
    return -1;
  /* unwind epilogue (trap/stop unwind paths) */
  wj_bind(j, c->unwind);
  wja_epilogue_unwind(j);
  /* patch fixups (labels are function-local) */
  for (uint32_t k = 0; k < j->nfixups; k++) {
    uint32_t target = j->lab_at[j->fixups[k].label - 1];
    if (target == 0xffffffffu)
      return -1; /* unbound label: corrupt stream — fall back */
    if (wja_patch(j, j->fixups[k].kind, j->fixups[k].at, target))
      return -1; /* branch out of range — fall back */
  }
  return 0;
}

/* ------------------------------------------------------- driver api */

static void *jalloc(wasm_alloc *al, size_t n) {
  return al->alloc(al->ctx, n ? n : 1);
}

static void jerr(char *err, size_t errsz, const char *msg) {
  size_t i = 0;
  if (!err || !errsz)
    return;
  while (msg[i] && i + 1 < errsz) {
    err[i] = msg[i];
    i++;
  }
  err[i] = 0;
}

int wasm_jit_available(void) { return 1; }

int wasm_jit_compile_all(wasm_instance *in, char *err, size_t errsz) {
  const wasm_module *m = in->m;
  struct wjit *j;
  wjc c;
  uint32_t fi;

  j = (struct wjit *)jalloc(in->al, sizeof(*j));
  if (!j)
    goto oom;
  memset(j, 0, sizeof(*j));
  j->al = in->al;
  in->jit = j;

  j->fns = (struct wjfunc *)jalloc(in->al, (m->nfuncs ? m->nfuncs : 1) * sizeof(*j->fns));
  j->thunks = (wslot *)jalloc(in->al, (m->nfuncs ? m->nfuncs : 1) * sizeof(wslot));
  if (!j->fns || !j->thunks)
    goto oom;
  memset(j->fns, 0, (m->nfuncs ? m->nfuncs : 1) * sizeof(*j->fns));

  memset(&c, 0, sizeof(c));
  c.j = j;

  for (fi = 0; fi < m->nfuncs; fi++) {
    wcallobj *cb = &in->cbs[m->nimp_funcs + fi];
    const wfunc *wf = &m->funcs[fi];
    uint32_t start = j->len;
    uint32_t nloc;
    wcur lc;
    uint32_t li = 0;

    /* per-function compiler state */
    j->nfixups = 0;
    j->nlab = 0;
    c.cb = cb;
    c.slots = cb->entry;
    c.ns = cb->ns;
    c.lo = cb->nparams + cb->nlocals_extra;
    c.h = 0;
    c.nfree = 0;
    c.failed = 0;
    for (int k = 0; k < WJ_NROP; k++)
      c.freeops[c.nfree++] = WJ_ROP0 + k;

    c.regof = (int32_t *)jalloc(
        in->al, (cb->maxstack ? cb->maxstack : 1) * sizeof(*c.regof));
    c.dirty = (uint8_t *)jalloc(in->al, (cb->maxstack ? cb->maxstack : 1));
    c.slot_label = (uint32_t *)jalloc(in->al, (c.ns ? c.ns : 1) * sizeof(uint32_t));
    c.localtype = (uint8_t *)jalloc(in->al, (c.lo ? c.lo : 1));
    if (!c.regof || !c.dirty || !c.slot_label || !c.localtype)
      goto oom_fn;
    memset(c.regof, 0xff,
           (cb->maxstack ? cb->maxstack : 1) * sizeof(*c.regof)); /* -1 */
    memset(c.dirty, 0, cb->maxstack ? cb->maxstack : 1);
    memset(c.slot_label, 0, (c.ns ? c.ns : 1) * sizeof(uint32_t));

    /* local types: params first, then the decl pairs (count, vt) */
    for (uint32_t k = 0; k < cb->nparams; k++)
      c.localtype[k] = m->types[cb->typeidx].params[k];
    li = cb->nparams;
    lc.p = wf->locals;
    lc.end = wf->locals + wf->locals_len;
    if (w_u32(&lc, &nloc)) {
      jerr(err, errsz, "jit: bad locals");
      goto fail_fn;
    }
    for (uint32_t k = 0; k < nloc; k++) {
      uint32_t cnt;
      uint8_t vt;
      if (w_u32(&lc, &cnt) || w_valtype(&lc, &vt)) {
        jerr(err, errsz, "jit: bad locals");
        goto fail_fn;
      }
      for (uint32_t q = 0; q < cnt && li < c.lo; q++)
        c.localtype[li++] = vt;
    }

    c.unwind = wj_label_new(j);
    if (!c.unwind)
      goto oom_fn;

    if (c.lo + cb->maxstack > WJ_MAX_FRAME_SLOTS) {
      /* frame too large for slot immediates: interpreter fallback */
      in->al->free(in->al->ctx, c.regof);
      in->al->free(in->al->ctx, c.dirty);
      in->al->free(in->al->ctx, c.slot_label);
      in->al->free(in->al->ctx, c.localtype);
      continue;
    }

    if (translate(&c) == 0) {
      /* success: entry offset stored until publish; install the
       * op_jit_enter thunk (original stream kept in thunk->next for
       * debugging/fallback) */
      j->fns[fi].code = (void *)(uintptr_t)start; /* entry offset */
      cb->jit = &j->fns[fi];
      j->thunks[fi] = (wslot){.fn = op_jit_enter,
                              .next = cb->entry,
                              .aux = cb,
                              .a = 0,
                              .b = 0,
                              .c = 0,
                              .d = 0};
      cb->entry = &j->thunks[fi];
    } else {
      j->len = start; /* truncate: interpreter fallback */
    }
    in->al->free(in->al->ctx, c.regof);
    in->al->free(in->al->ctx, c.dirty);
    in->al->free(in->al->ctx, c.slot_label);
    in->al->free(in->al->ctx, c.localtype);
    continue;
  oom_fn:
    in->al->free(in->al->ctx, c.regof);
    in->al->free(in->al->ctx, c.dirty);
    in->al->free(in->al->ctx, c.slot_label);
    in->al->free(in->al->ctx, c.localtype);
    goto oom;
  fail_fn:
    in->al->free(in->al->ctx, c.regof);
    in->al->free(in->al->ctx, c.dirty);
    in->al->free(in->al->ctx, c.slot_label);
    in->al->free(in->al->ctx, c.localtype);
    return -1;
  }

  if (j->len) {
    j->exec = wjit_publish(j->buf, (size_t)j->len * 4);
    if (!j->exec) {
      jerr(err, errsz, "jit: publish failed");
      return -1;
    }
    j->exec_len = (size_t)j->len * 4;
    j->published = 1;
    for (fi = 0; fi < m->nfuncs; fi++)
      if (in->cbs[m->nimp_funcs + fi].jit) {
        j->fns[fi].code = (char *)j->exec + (uintptr_t)j->fns[fi].code * 4;
      }
  }
  return 0;
oom:
  jerr(err, errsz, "out of memory");
  return -1;
}

void wasm_jit_free(wasm_instance *in) {
  struct wjit *j = in->jit;
  if (!j)
    return;
  /* NOTE(exec): the published page stays mapped for the process
   * lifetime (hosts exit with the instance; kernel integration will
   * add an unmap hook when exec pages come from the kernel pool) */
  if (j->buf)
    in->al->free(in->al->ctx, j->buf);
  if (j->fixups)
    in->al->free(in->al->ctx, j->fixups);
  if (j->lab_at)
    in->al->free(in->al->ctx, j->lab_at);
  if (j->fns)
    in->al->free(in->al->ctx, j->fns);
  if (j->thunks)
    in->al->free(in->al->ctx, j->thunks);
  in->al->free(in->al->ctx, j);
  in->jit = NULL;
}

} // namespace wasm
} // namespace moos
